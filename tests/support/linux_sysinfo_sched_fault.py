"""Inject one controlled fake result into a traced x86-64 child's query syscall.

Test-only; nothing here runs against production. One target syscall number
is selected with `--syscall N`. Modes:

* default — the first matching call is skipped and returns -EINTR. The
  stage-11 read-only queries declare an EINTR-retry policy in their host
  helpers, so the program must still succeed and the report must show a
  second (real) call. This checks the declared retry policy only — it does
  not reproduce kernel signal delivery: a skipped syscall has no kernel
  side effects, unlike a signal arriving mid-syscall.
* `--poke-bytes=N --return-n=M` (or `--poke-hex=HEX`, same return
  handling) — the first matching call is skipped; the
  first N bytes of the helper's private staging record are overwritten with
  the known pattern b[i] = i + 1 via POKEDATA (buffer register below), and
  the call "returns" M. This gives a deterministic record for the facade
  to decode (capget) or reject as inconsistent (sched_getattr size), or an
  anomalous scalar result (getpriority 41, sched_getscheduler 2^40|1) for
  the helper/facade range checks. The injection exercises validation only
  — it does not reproduce any real kernel write path.
* `--count-only` — nothing is injected: the report only counts syscalls
  that actually reached the kernel, which proves that locally rejected
  arguments never issue one.
* `--fake-return=N` — the first matching call is skipped and returns N
  (e.g. -38 ENOSYS, -16, -17, -4095, -4096, or a fabricated success such
  as ioprio raw 0). The poke modes above are the record-carrying variant;
  `--poke-hex=HEX` pokes explicit record bytes instead of the i+1 pattern.
* `--seccomp-syscall=N` — no ptrace: fork a child that installs a seccomp
  filter returning ERRNO|0 for syscall N (a fabricated success that never
  writes anything) and execs the program. This exercises the helpers'
  no-write behaviour (zeroed/sentinel staging) against a real filter
  rather than a tracer. The report counts it as one injected, zero
  executed calls.

Buffer register holding the kernel record pointer per syscall (the host
helpers stage privately, so this is the helper's stack record, never the
Golda caller's buffer directly): getcpu/sysinfo/times take the record in
rdi; sched_getparam/sched_rr_get_interval/sched_getattr/capget take it in
rsi. Scalar-returning syscalls have no buffer and cannot be poked.

The caller supplies report and program paths after the flags;
stdin/stdout/stderr are inherited. No production dependency.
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


def peek(pid, addr):
    # PEEKDATA returns the word in rax; ctypes c_long holds it, but the
    # ptrace return type c_long makes -1 ambiguous — error paths here are
    # fatal anyway (we only peek live child memory we just stopped).
    result = libc.ptrace(2, pid, ctypes.c_void_p(addr), None)
    return result & 0xFFFFFFFFFFFFFFFF


def poke(pid, addr, word):
    result = libc.ptrace(5, pid, ctypes.c_void_p(addr), ctypes.c_ulonglong(word))
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace POKEDATA')


NAMES = {
    99: 'sysinfo', 100: 'times', 140: 'getpriority', 143: 'sched_getparam',
    145: 'sched_getscheduler', 146: 'sched_get_priority_max',
    147: 'sched_get_priority_min', 148: 'sched_rr_get_interval',
    252: 'ioprio_get', 309: 'getcpu', 315: 'sched_getattr', 125: 'capget',
    # Stage-14 std.os signal/wait/sched-control ops.
    14: 'sigprocmask', 24: 'sched_yield', 127: 'sigpending',
    128: 'sigtimedwait', 129: 'sigqueue', 130: 'sigsuspend',
    142: 'sched_setparam', 144: 'sched_setscheduler',
    203: 'sched_setaffinity', 234: 'tgkill', 247: 'waitid',
    270: 'pselect', 289: 'signalfd', 297: 'tgsigqueue',
    314: 'sched_setattr',
}
# Register holding the (helper-staged) kernel record for poke mode.
BUFFER_REG = {
    309: 'rdi', 99: 'rdi', 100: 'rdi',
    143: 'rsi', 148: 'rsi', 315: 'rsi', 125: 'rsi',
    # Stage-14 helpers that stage a private record the kernel writes:
    # sigprocmask oset (arg3), pselect readfds (arg2), waitid infop (arg3),
    # sched_setaffinity mask (arg3), sched_setattr attr (arg2).
    14: 'rdx', 270: 'rsi', 247: 'rdx', 203: 'rdx', 314: 'rsi',
}

args = sys.argv[1:]
count_only = '--count-only' in args
args = [a for a in args if a != '--count-only']
target = None
poke_bytes = None
poke_hex = None
return_n = None
fake_return_arg = None
seccomp_syscall = None
rest = []
for arg in args:
    if arg.startswith('--syscall='):
        target = int(arg.split('=', 1)[1])
    elif arg.startswith('--poke-bytes='):
        poke_bytes = int(arg.split('=', 1)[1])
    elif arg.startswith('--poke-hex='):
        poke_hex = bytes.fromhex(arg.split('=', 1)[1])
    elif arg.startswith('--return-n='):
        return_n = int(arg.split('=', 1)[1])
    elif arg.startswith('--fake-return='):
        fake_return_arg = int(arg.split('=', 1)[1])
    elif arg.startswith('--seccomp-syscall='):
        seccomp_syscall = int(arg.split('=', 1)[1])
    else:
        rest.append(arg)
args = rest
report, executable = args
if seccomp_syscall is not None:
    if seccomp_syscall not in NAMES:
        raise SystemExit(f'--seccomp-syscall must be one of {sorted(NAMES)}')
    if count_only or poke_bytes is not None or poke_hex is not None or \
            return_n is not None or fake_return_arg is not None or target is not None:
        raise SystemExit('--seccomp-syscall cannot be combined with other modes')
    # Fork a child that installs SECCOMP_RET_ERRNO|0 for the target number
    # (a fabricated success that executes nothing and writes nothing),
    # then execs. The parent only reports the exit code.
    class SockFilter(ctypes.Structure):
        _fields_ = [('code', ctypes.c_ushort), ('jt', ctypes.c_ubyte),
                    ('jf', ctypes.c_ubyte), ('k', ctypes.c_uint)]

    class SockFprog(ctypes.Structure):
        _fields_ = [('len', ctypes.c_ushort), ('filter', ctypes.POINTER(SockFilter))]

    BPF_LD, BPF_W, BPF_ABS = 0x00, 0x00, 0x20
    BPF_JMP, BPF_JEQ, BPF_K = 0x05, 0x10, 0x00
    BPF_RET = 0x06
    RET_ERRNO0 = 0x00050000
    RET_ALLOW = 0x7FFF0000
    AUDIT_ARCH_X86_64 = 0xC000003E
    prog_filter = (SockFilter * 6)(
        SockFilter(BPF_LD | BPF_W | BPF_ABS, 0, 0, 4),                    # arch
        SockFilter(BPF_JMP | BPF_JEQ | BPF_K, 0, 3, AUDIT_ARCH_X86_64),   # != -> ALLOW
        SockFilter(BPF_LD | BPF_W | BPF_ABS, 0, 0, 0),                    # nr
        SockFilter(BPF_JMP | BPF_JEQ | BPF_K, 0, 1, seccomp_syscall),     # == -> ERRNO0
        SockFilter(BPF_RET | BPF_K, 0, 0, RET_ERRNO0),
        SockFilter(BPF_RET | BPF_K, 0, 0, RET_ALLOW),
    )
    prog = SockFprog(6, prog_filter)
    pid = os.fork()
    if pid == 0:
        if libc.prctl(38, 1, 0, 0, 0) != 0:  # PR_SET_NO_NEW_PRIVS
            os._exit(125)
        if libc.syscall(317, 1, 0, ctypes.byref(prog)) != 0:  # seccomp SET_MODE_FILTER
            os._exit(126)
        os.execv(executable, [executable])
        os._exit(127)
    _, status = os.waitpid(pid, 0)
    code = os.waitstatus_to_exitcode(status)
    sname = NAMES[seccomp_syscall]
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': {sname: 0}, 'injected': {sname: 1}, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
if target not in NAMES:
    raise SystemExit(f'--syscall must be one of {sorted(NAMES)}')
if poke_hex is not None:
    if target not in BUFFER_REG:
        raise SystemExit(f'syscall {target} has no buffer to poke')
    poke_bytes = len(poke_hex)
if poke_bytes is not None and target not in BUFFER_REG:
    raise SystemExit(f'syscall {target} has no buffer to poke')
if poke_bytes is not None and return_n is None and fake_return_arg is None:
    raise SystemExit('--poke-bytes/--poke-hex requires --return-n or --fake-return')
if return_n is not None and fake_return_arg is not None:
    raise SystemExit('--return-n and --fake-return are mutually exclusive')
if count_only and (poke_bytes is not None or return_n is not None or fake_return_arg is not None):
    raise SystemExit('--count-only cannot be combined with an injection mode')
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
name = NAMES[target]
counts = {name: 0}
injected = {name: 0}
active, entering, syscall, inject = False, True, -1, False
fake_return = None
observed = []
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
                if active and syscall == target:
                    observed.append([regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8])
                    counts[name] += 1
                    if not count_only and injected[name] == 0:
                        inject = True
                        injected[name] += 1
                        if poke_bytes is not None:
                            buf = getattr(regs, BUFFER_REG[target])
                            for offset in range(0, poke_bytes, 8):
                                tail = min(8, poke_bytes - offset)
                                if poke_hex is not None:
                                    chunk = poke_hex[offset:offset + tail]
                                    if tail < 8:  # keep bytes past the poke
                                        orig = peek(pid, buf + offset).to_bytes(8, 'little')
                                        chunk = chunk + orig[tail:]
                                    word = int.from_bytes(chunk, 'little')
                                else:
                                    word = int.from_bytes(
                                        bytes(offset + k + 1 for k in range(tail)),
                                        'little')
                                poke(pid, buf + offset, word)
                        if return_n is not None:
                            fake_return = return_n
                        elif fake_return_arg is not None:
                            fake_return = fake_return_arg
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
    # Syscall ABI register checks for every observed call. These are the
    # ranges the host helpers guarantee before issuing the syscall, so a
    # violation would mean a locally rejected argument leaked through (or a
    # helper emitted the wrong register). pid/ID words are unsigned here:
    # negative Golda ints never reach the kernel.
    INT_MAX = 2147483647
    if target == 309:  # getcpu(cpu=rdi, node=rsi, tcache=rdx)
        assert all(r[2] == 0 for r in observed)
        assert all(r[0] > 0 and r[1] == r[0] + 4 for r in observed)
    elif target == 140:  # getpriority(which=rdi, who=rsi)
        assert all(r[0] in (0, 1, 2) for r in observed)
        assert all(r[1] <= INT_MAX for r in observed)
    elif target == 252:  # ioprio_get(which=rdi, who=rsi)
        assert all(r[0] in (1, 2, 3) for r in observed)
        assert all(r[1] <= INT_MAX for r in observed)
    elif target == 315:  # sched_getattr(pid=rdi, attr=rsi, size=rdx=56, flags=r10=0)
        assert all(r[0] <= INT_MAX for r in observed)
        assert all(r[2] == 56 and r[3] == 0 for r in observed)
    elif target in (145, 143, 148):  # pid=rdi
        assert all(r[0] <= INT_MAX for r in observed)
    elif target in (146, 147):  # policy=rdi, closed set only
        assert all(r[0] in (0, 1, 2, 3, 5, 6) for r in observed)
    elif target == 125:  # capget(header=rdi, data=rsi)
        assert all(r[0] > 0 and r[1] > 0 for r in observed)
    elif target == 14:  # rt_sigprocmask(how=rdi, nset=rsi, oset=rdx, size=r10)
        assert all(r[0] in (0, 1, 2) and r[1] > 0 and r[2] > 0 for r in observed)
        assert all(r[3] == 8 for r in observed)
    elif target in (127, 130):  # rt_sigpending/set: uset/unewset=rdi, size=rsi=8
        assert all(r[0] > 0 and r[1] == 8 for r in observed)
    elif target == 128:  # rt_sigtimedwait(uthese=rdi, uinfo=rsi, uts=rdx, size=r10)
        assert all(r[0] > 0 and r[3] == 8 for r in observed)
    elif target == 129:  # rt_sigqueueinfo(pid=rdi, sig=rsi, uinfo=rdx)
        assert all(0 < r[0] <= INT_MAX and r[1] in range(1, 65) and r[2] > 0 for r in observed)
    elif target == 297:  # rt_tgsigqueueinfo(tgid=rdi, pid=rsi, sig=rdx, uinfo=r10)
        assert all(0 < r[0] <= INT_MAX and 0 < r[1] <= INT_MAX for r in observed)
        assert all(r[2] in range(1, 65) and r[3] > 0 for r in observed)
    elif target == 234:  # tgkill(tgid=rdi, pid=rsi, sig=rdx)
        assert all(0 < r[0] <= INT_MAX and 0 < r[1] <= INT_MAX for r in observed)
        assert all(r[2] in range(1, 65) for r in observed)
    elif target == 247:  # waitid(idtype=rdi, idp=rsi, infop=rdx, options=r8)
        assert all(r[0] == 0 and r[1] > 0 and r[2] > 0 and r[4] == 0 for r in observed)
    elif target == 270:  # pselect(nfds=rdi, in=rsi, out=rdx, exc=r10, ts=r8, mask=r9)
        assert all(r[0] >= 0 for r in observed)
        assert all(r[4] > 0 and r[5] > 0 for r in observed)
    elif target == 289:  # signalfd(fd=rdi=-1, mask=rsi, size=rdx=8, flags=r10)
        assert all(r[0] == 0xFFFFFFFFFFFFFFFF for r in observed)
        assert all(r[1] > 0 and r[2] == 8 for r in observed)
        assert all(r[3] in (0x80000, 0x80800) for r in observed)
    elif target in (142, 144):  # sched_setparam/setscheduler(pid=rdi, ...)
        assert all(r[0] <= INT_MAX and r[1] > 0 for r in observed)
    elif target == 314:  # sched_setattr(pid=rdi, attr=rsi, size=rdx=56, flags=r10=0)
        assert all(r[0] <= INT_MAX and r[1] > 0 for r in observed)
        assert all(r[2] == 56 and r[3] == 0 for r in observed)
    elif target == 203:  # sched_setaffinity(pid=rdi, size=rsi, mask=rdx)
        assert all(r[0] <= INT_MAX and r[2] > 0 for r in observed)
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
