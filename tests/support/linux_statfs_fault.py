#!/usr/bin/env python3
"""Stage-12 statfs staging-published fault fixture (tests I12 §2).

Usage: linux_statfs_fault.py EXECUTABLE WRITE_BYTES [--report FILE]

Runs EXECUTABLE under ptrace and observes the statfs syscall (NR137). At
syscall-exit it reports the staging pointer (rsi) and publishes only the
first WRITE_BYTES bytes (type+bsize words zeroed), forcing rax=0. The gld
facade validates published fields (frsize>0 — frsize lives past the partial
write, so it stays at the pre-call zero) and must refuse with Err(-5)
instead of handing out an unwritten record.

The JSON report records {"seen", "injected", "written_bytes", "frsize"}.
"""
import argparse
import ctypes
import json
import os
import signal
import sys

STATFS = 137

class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp fs_base gs_base ds es fs'.split())]

libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long


def ptrace(request, pid, data=0):
    r = libc.ptrace(request, pid, None, data)
    if r == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return r


def peek(pid, address):
    libc.ptrace.restype = ctypes.c_ulong
    word = libc.ptrace(2, pid, ctypes.c_void_p(address), None)
    if word == 0xffffffffffffffff and ctypes.get_errno() != 0:
        raise OSError(ctypes.get_errno(), 'PEEKDATA')
    return word & 0xffffffffffffffff


def poke(pid, address, word):
    libc.ptrace.restype = ctypes.c_long
    r = libc.ptrace(5, pid, ctypes.c_void_p(address), ctypes.c_void_p(word))
    if r == -1:
        raise OSError(ctypes.get_errno(), 'POKEDATA')


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('executable')
    ap.add_argument('write_bytes', type=int)
    ap.add_argument('--report', default=None)
    args = ap.parse_args()

    pid = os.fork()
    if pid == 0:
        ptrace(0, 0)  # PTRACE_TRACEME
        os.kill(os.getpid(), signal.SIGSTOP)
        os.execv(args.executable, [args.executable])
    _, status = os.waitpid(pid, 0)
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)  # SYSCALL

    entering = True
    active = False
    staging = None
    injected = False
    report = {"seen": None, "injected": False, "written_bytes": 0, "frsize": None}

    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                if active and regs.orig_rax == STATFS:
                    staging = regs.rsi if regs.rsi else None
            else:
                if regs.orig_rax == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if active and regs.orig_rax == STATFS and staging and not injected:
                    # Synthetic success publishing only the first WRITE_BYTES
                    # bytes: keep type+bsize (first8) and zero everything past
                    # them so frsize (offset40) stays unpublished (=0).
                    regs.rax = 0
                    ptrace(13, pid, ctypes.byref(regs))
                    if args.write_bytes >= 8:
                        for off in range(8, 120, 8):
                            poke(pid, staging + off, 0)
                    report["injected"] = True
                    report["written_bytes"] = args.write_bytes
                    report["frsize"] = peek(pid, staging + 40) & 0xffffffff
                    injected = True
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig == signal.SIGTRAP else sig)

    libc.ptrace(17, pid, None, None)  # KILL if still alive
    try:
        os.waitpid(pid, 0)
    except ChildProcessError:
        pass
    print(json.dumps(report), file=sys.stderr)
    if args.report:
        with open(args.report, 'w') as handle:
            json.dump(report, handle)
    return 0


if __name__ == '__main__':
    sys.exit(main())
