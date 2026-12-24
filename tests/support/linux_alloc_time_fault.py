"""Inject one substituted result into each watched stage-10 syscall.

Generalized ptrace harness for the file-allocation/locking/transfer and
clock/epoll wrappers. `--watch` takes a comma-separated list of x86-64
syscall numbers; the first entry of each watched number is cancelled
(orig_rax = -1, so the kernel never executes it) and its exit result is
replaced:

* `--inject eintr` (default): rax = -EINTR;
* `--inject rax:<value>`: rax = <value> (signed; negative values model
  errno returns such as -38 ENOSYS, positive values model short counts).

With `--count-only` nothing is injected: the report only counts entries
of the watched numbers, which proves that locally rejected arguments
never issue a syscall at all.

The report counts EVERY entry of a watched number, including entries
after the injection. That is what makes "no automatic retry" provable:
a wrapper that restarted the call would show calls=2 while injected
stays 1.

Proof boundaries of ptrace injection: it demonstrates how the WRAPPER
behaves given a substituted syscall result (errno or count), i.e.
EINTR/ENOSYS surfacing, short-count publication and local-reject
discipline. It does not demonstrate that the Linux kernel ever produces
such results — real kernel semantics are covered by the roundtrip tests
— and it does not depend on kernel policy because the watched syscall
never executes.

SIGPIPE disposition modes (neither touches the tracer's own signals):

* `--sigpipe-block-unblock-after <nr>`: block SIGPIPE in the tracee
  before exec (PTRACE_SETSIGMASK; the mask survives exec), let syscall
  `nr` run for real, record whether it returned -EPIPE, then clear the
  mask. The already-pending SIGPIPE is delivered under the default
  disposition and the tracee dies with signal 13 — the observed
  contract of "blocked is not final: pending delivery kills later".
* `--suppress-signal <signo>`: at a signal-delivery stop for `signo`,
  re-continue without delivering it. The syscall result the tracee
  observes (-EPIPE for a broken pipe) is exactly what a caught handler
  that returns produces; the tracer stands in for the handler because
  Golda's static ET_EXEC image has no loader and the facade exposes no
  disposition API. The tracee's own disposition is never modified.

The caller supplies report and executable paths; stdin/stdout/stderr
are inherited. No production dependency.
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
        'orig_rax rip cs eflags rsp fs_base gs_base ds es fs gs').split()]


libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.argtypes = [
    ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p]
libc.ptrace.restype = ctypes.c_long


def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result


args = sys.argv[1:]
count_only = '--count-only' in args
trace = '--trace' in args
args = [a for a in args if a not in ('--count-only', '--trace')]
watch = None
if '--watch' in args:
    idx = args.index('--watch')
    watch = [int(x) for x in args[idx + 1].split(',')]
    del args[idx:idx + 2]
inject_spec = 'eintr'
if '--inject' in args:
    idx = args.index('--inject')
    inject_spec = args[idx + 1]
    del args[idx:idx + 2]
sigpipe_unblock_after = None
if '--sigpipe-block-unblock-after' in args:
    idx = args.index('--sigpipe-block-unblock-after')
    sigpipe_unblock_after = int(args[idx + 1])
    del args[idx:idx + 2]
suppress_signal = None
if '--suppress-signal' in args:
    idx = args.index('--suppress-signal')
    suppress_signal = int(args[idx + 1])
    del args[idx:idx + 2]
if len(args) != 2:
    raise SystemExit('usage: linux_alloc_time_fault.py [--count-only] '
                     '[--watch n[,n...]] [--inject eintr|rax:<value>] '
                     '[--sigpipe-block-unblock-after n] '
                     '[--suppress-signal n] '
                     'report executable')
if sigpipe_unblock_after is not None:
    # The syscall must run for real: no injection in this mode.
    count_only = True
    if watch is None:
        watch = [sigpipe_unblock_after]
if not watch:
    raise SystemExit('--watch is required')
if inject_spec == 'eintr':
    inject_rax = -errno.EINTR
elif inject_spec.startswith('rax:'):
    inject_rax = int(inject_spec[4:], 0)
else:
    raise SystemExit(f'unknown --inject spec: {inject_spec!r}')
report, executable = args

pid = os.fork()
if pid == 0:
    if sigpipe_unblock_after is not None or suppress_signal is not None:
        # Both SIGPIPE modes need the DEFAULT disposition in the tracee:
        # Python starts with SIGPIPE ignored, and an ignored signal is
        # never queued (nothing becomes pending, no delivery stop ever
        # reaches the tracer). Only this forked child changes its own
        # disposition — the caller's is untouched — and SIG_DFL survives
        # the exec that follows.
        signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
counts = {str(nr): 0 for nr in watch}
injected = {str(nr): 0 for nr in watch}
watched = set(watch)
active, entering, syscall, inject = False, True, -1, False
inject_target = 0
saw_epipe = False
unblocked = False
suppressed = 0
try:
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status):
        raise RuntimeError('child failed to enter tracing stop')
    if sigpipe_unblock_after is not None:
        # Block SIGPIPE in the tracee before exec; the mask survives exec.
        blocked = ctypes.c_uint64(1 << 13)  # SIGPIPE
        result = libc.ptrace(0x420b, pid,
                             ctypes.c_void_p(8), ctypes.c_void_p(ctypes.addressof(blocked)))
        if result == -1:
            raise OSError(ctypes.get_errno(), 'PTRACE_SETSIGMASK(block)')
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
                if active and syscall in watched:
                    key = str(syscall)
                    counts[key] += 1
                    if trace:
                        print(f"TRACE nr={syscall} rdi={regs.rdi} rsi={regs.rsi} rdx={regs.rdx} rcx={regs.rcx} r8={regs.r8} r9={regs.r9}", file=sys.stderr)
                    if not count_only and injected[key] == 0:
                        inject = True
                        injected[key] += 1
                        inject_target = regs.rdi
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))  # SETREGS
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if inject:
                    regs.rax = inject_rax & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
                if (sigpipe_unblock_after is not None and active
                        and syscall == sigpipe_unblock_after and not unblocked):
                    saw_epipe = ctypes.c_longlong(regs.rax).value == -errno.EPIPE
                    unblocked = True
                    # Clear the mask: the pending SIGPIPE is delivered on
                    # resume under SIG_DFL and terminates the tracee.
                    empty = ctypes.c_uint64(0)
                    result = libc.ptrace(0x420b, pid,
                                         ctypes.c_void_p(8), ctypes.c_void_p(ctypes.addressof(empty)))
                    if result == -1:
                        raise OSError(ctypes.get_errno(), 'PTRACE_SETSIGMASK(unblock)')
            entering = not entering
            ptrace(24, pid)
        elif suppress_signal is not None and stopped == suppress_signal:
            # Caught-handler contract: delivery suppressed, the tracee
            # resumes with the syscall result (-EPIPE) as a returning
            # handler would leave it. The tracee's disposition is untouched.
            suppressed += 1
            ptrace(24, pid)  # continue without delivering
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    with open(report, 'w', encoding='utf-8') as output:
        report_extra = {}
        if sigpipe_unblock_after is not None:
            report_extra['sigpipe'] = {
                'saw_epipe': saw_epipe,
                'unblocked': unblocked,
                'unblock_after': sigpipe_unblock_after,
            }
        if suppress_signal is not None:
            report_extra['suppressed_signal'] = suppress_signal
            report_extra['suppressed'] = suppressed
        json.dump({
            'calls': counts,
            'injected': injected,
            'inject': {'mode': inject_spec},
            'exit': code,
            **report_extra,
        }, output)
    sys.exit(0)  # the program's exit code lives in the report JSON
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
