#!/usr/bin/env python3
"""Stage-12 statx staging-published fault fixture (tests I12 §1).

Usage: linux_statx_fault.py EXECUTABLE MASK WRITE_BYTES [--report FILE]

Runs EXECUTABLE under ptrace and observes the statx syscall (NR332). At
syscall-exit it reports the staging pointer (r8) and optionally publishes a
PARTIAL staging write (WRITE_BYTES bytes) with the mask word zeroed, then
forces rax=0 (synthetic success). The gld facade must refuse the record
(decode Err(-5)) instead of handing out an unwritten buffer:

  - WRITE_BYTES=8  : first word (mask) zeroed → seen==0 → refusal;
  - WRITE_BYTES=0  : synthetic success with the zeroed staging buffer →
    same refusal, proving copy-out happens only on a published record.

The JSON report records {"seen", "injected", "written_bytes", "mask"}.
"""
import argparse
import ctypes
import json
import os
import signal
import sys

STATX = 332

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
    ap.add_argument('mask', type=int)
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
    seen_mask = None
    report = {"seen": None, "injected": False, "written_bytes": 0, "mask": args.mask}

    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                if active and regs.orig_rax == STATX:
                    staging = regs.r8 if regs.r8 else None
                    seen_mask = peek(pid, staging) & 0xffffffff if staging else None
                    if args.write_bytes == 0:
                        # Synthetic success without a kernel write: skip the
                        # syscall entirely (orig_rax=-1) so the staging buffer
                        # keeps the facade's pre-call zeroing.
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))
            else:
                if regs.orig_rax == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if active and regs.orig_rax in (STATX, 0xffffffffffffffff) and staging and not injected:
                    # Synthetic success: rax=0, then publish only WRITE_BYTES
                    # bytes of the staging buffer (mask word stays zeroed).
                    regs.rax = 0
                    ptrace(13, pid, ctypes.byref(regs))
                    if args.write_bytes >= 8:
                        poke(pid, staging, 0)  # mask word =0
                    report["injected"] = True
                    report["written_bytes"] = args.write_bytes
                    report["seen"] = seen_mask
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
