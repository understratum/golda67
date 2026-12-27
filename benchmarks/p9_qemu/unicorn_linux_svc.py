#!/usr/bin/env python3
"""Unicorn harness for golda linux-aarch64 / linux-riscv64 standalone ELFs.

Evidence level: EMULATION (Unicorn), not QEMU and not real hardware. Every
Linux syscall the program makes is intercepted, logged, and served by this
script. Supported set is the page-mapping subset plus exit/write:

  AArch64: svc #0, nr in x8, args x0..x5, result x0
  RISC-V:  ecall,  nr in a7,  args a0..a5, result a0

  nr  93 exit / 94 exit_group   -> stop, exit code = arg0
  nr  64 write                  -> print bytes, return len
  nr 222 mmap (anonymous)       -> bump-allocated region, returns address
  nr 226 mprotect               -> uc.mem_protect
  nr 215 munmap                 -> uc.mem_unmap
  nr 233 madvise                -> 0 (no-op, logged)
  other                         -> -38 (ENOSYS), logged

Usage: unicorn_linux_svc.py <aarch64|riscv64> <elf> [--trace-insns]
Exit status of this script: 0 if the emulated program exited normally,
1 if emulation faulted or an unsupported syscall was hit.
"""
import collections
import struct
import sys

from unicorn import (
    UC_ARCH_ARM64, UC_ARCH_RISCV, UC_HOOK_CODE, UC_HOOK_INTR, UC_MODE_ARM, UC_MODE_RISCV64,
    UC_PROT_ALL, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn import arm64_const as A
from unicorn import riscv_const as R

PAGE = 0x1000
MMAP_BASE = 0x4000_0000_0000
STACK_TOP = 0x7FFF_0000_0000
STACK_SIZE = 0x40_0000
SYS_NAMES = {93: "exit", 94: "exit_group", 64: "write", 222: "mmap", 226: "mprotect",
             215: "munmap", 233: "madvise"}
ENOSYS = -38
EM_AARCH64, EM_RISCV = 183, 243


def load_elf(uc, path, machine):
    data = open(path, "rb").read()
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        raise SystemExit(f"{path}: not an ELF64 little-endian file")
    e_machine = struct.unpack_from("<H", data, 18)[0]
    if e_machine != machine:
        raise SystemExit(f"{path}: e_machine={e_machine}, expected {machine}")
    entry = struct.unpack_from("<Q", data, 24)[0]
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phentsize, phnum = struct.unpack_from("<HH", data, 54)
    loads = []
    for i in range(phnum):
        p_type, p_flags, p_off, p_vaddr, _, p_filesz, p_memsz, _ = struct.unpack_from(
            "<IIQQQQQQ", data, phoff + i * phentsize)
        if p_type != 1:  # PT_LOAD
            continue
        lo = p_vaddr & ~(PAGE - 1)
        hi = (p_vaddr + p_memsz + PAGE - 1) & ~(PAGE - 1)
        uc.mem_map(lo, hi - lo, UC_PROT_ALL)
        uc.mem_write(p_vaddr, data[p_off:p_off + p_filesz])
        loads.append((p_vaddr, p_memsz, p_flags))
    return entry, loads


def build_stack(uc):
    """Linux initial stack: argc, argv, envp, auxv(AT_PAGESZ=4096, AT_NULL)."""
    uc.mem_map(STACK_TOP - STACK_SIZE, STACK_SIZE, UC_PROT_READ | UC_PROT_WRITE)
    name_addr = STACK_TOP - 0x100
    uc.mem_write(name_addr, b"prog\x00")
    words = [1, name_addr, 0, 0, 6, PAGE, 0, 0]
    sp = STACK_TOP - 0x1000
    uc.mem_write(sp, struct.pack("<%dQ" % len(words), *words))
    return sp


class Harness:
    def __init__(self, arch, path, trace_insns=False):
        self.arch = arch
        if arch == "aarch64":
            self.uc = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
            machine = EM_AARCH64
            self.REG = dict(pc=A.UC_ARM64_REG_PC, sp=A.UC_ARM64_REG_SP,
                            nr=A.UC_ARM64_REG_X8, ret=A.UC_ARM64_REG_X0,
                            args=[getattr(A, f"UC_ARM64_REG_X{i}") for i in range(6)],
                            x19=A.UC_ARM64_REG_X19)
            self.ecall_word = 0xD4000001  # svc #0
        else:
            self.uc = Uc(UC_ARCH_RISCV, UC_MODE_RISCV64)
            machine = EM_RISCV
            self.REG = dict(pc=R.UC_RISCV_REG_PC, sp=R.UC_RISCV_REG_SP,
                            nr=R.UC_RISCV_REG_A7, ret=R.UC_RISCV_REG_A0,
                            args=[getattr(R, f"UC_RISCV_REG_A{i}") for i in range(6)],
                            x19=R.UC_RISCV_REG_X19)
            self.ecall_word = 0x00000073  # ecall
        self.entry, self.loads = load_elf(self.uc, path, machine)
        self.sp = build_stack(self.uc)
        self.mmap_next = MMAP_BASE
        self.regions = {}  # addr -> len
        self.log = []      # (nr, name, args, ret)
        self.exit_code = None
        self.fault = None
        self.trace_insns = trace_insns
        self.ring = collections.deque(maxlen=200)  # (addr, size, bytes) of recent insns
        self.uc.hook_add(UC_HOOK_INTR, self.on_intr)
        self.uc.hook_add(UC_HOOK_CODE, self.on_insn)  # ring buffer for the tail dump

    def on_insn(self, uc, addr, size, _):
        self.ring.append((addr, size, bytes(uc.mem_read(addr, size))))
        if self.trace_insns:
            print(f"  insn 0x{addr:x} size={size}")

    def dump_tail(self, uc):
        """Disassemble the last instructions and dump the register file."""
        try:
            import capstone
            if self.arch == "aarch64":
                md = capstone.Cs(capstone.CS_ARCH_ARM64, capstone.CS_MODE_ARM)
            else:
                md = capstone.Cs(capstone.CS_ARCH_RISCV, capstone.CS_MODE_RISCV64)
        except ImportError:
            md = None
        print("--- last instructions before exit (oldest first) ---")
        for addr, size, raw in self.ring:
            if md is not None:
                ins = next(md.disasm(raw, addr), None)
                text = f"{ins.mnemonic} {ins.op_str}" if ins else raw.hex()
            else:
                text = raw.hex()
            print(f"  0x{addr:x}: {text}")
        if self.arch == "aarch64":
            regs_ids = {f"x{i}": getattr(A, f"UC_ARM64_REG_X{i}") for i in list(range(0, 9)) + [9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 29, 30]}
            regs_ids["sp"] = A.UC_ARM64_REG_SP
        else:
            regs_ids = {f"a{i}": getattr(R, f"UC_RISCV_REG_A{i}") for i in range(8)}
            regs_ids["sp"] = R.UC_RISCV_REG_SP
        regs = [f"{n}=0x{uc.reg_read(cid):x}" for n, cid in regs_ids.items()]
        print("--- registers at exit: " + " ".join(regs))

    def on_intr(self, uc, intno, _):
        pc = uc.reg_read(self.REG["pc"])
        # Unicorn may report PC either at the trapping instruction or after it.
        # Accept only a trap whose instruction word is the syscall instruction.
        words = {a: struct.unpack("<I", uc.mem_read(a, 4))[0] for a in (pc, pc - 4)}
        if self.ecall_word not in words.values():
            self.fault = f"interrupt {intno} at 0x{pc:x} (not a syscall instruction)"
            uc.emu_stop()
            return
        nr = uc.reg_read(self.REG["nr"])
        args = [uc.reg_read(r) for r in self.REG["args"]]
        ret = self.syscall(uc, nr, args)
        name = SYS_NAMES.get(nr, f"sys{nr}")
        self.log.append((nr, name, args[:3], ret))
        print(f"  svc nr={nr}({name}) args={[hex(a) for a in args[:3]]} -> {ret}")
        if self.exit_code is not None:
            if self.exit_code == 102:
                self.dump_tail(uc)
            uc.emu_stop()
            return
        uc.reg_write(self.REG["ret"], ret & (2**64 - 1))

    def syscall(self, uc, nr, args):
        if nr in (93, 94):
            self.exit_code = args[0] & 0xFF
            return 0
        if nr == 64:
            fd, buf, n = args[0], args[1], args[2]
            if fd in (1, 2):
                sys.stdout.write(uc.mem_read(buf, n).decode("latin1"))
            return n
        if nr == 222:
            length, prot = args[1], args[2]
            if length == 0:
                return -22
            size = (length + PAGE - 1) & ~(PAGE - 1)
            addr = self.mmap_next
            self.mmap_next += size + PAGE
            perms = UC_PROT_READ | UC_PROT_WRITE
            if prot & 4:
                perms |= UC_PROT_EXEC
            uc.mem_map(addr, size, perms)
            self.regions[addr] = size
            return addr
        if nr == 226:
            addr, length, prot = args[0], args[1], args[2]
            perms = 0
            if prot & 1:
                perms |= UC_PROT_READ
            if prot & 2:
                perms |= UC_PROT_WRITE
            if prot & 4:
                perms |= UC_PROT_EXEC
            try:
                uc.mem_protect(addr, (length + PAGE - 1) & ~(PAGE - 1), perms)
            except UcError:
                return -22
            return 0
        if nr == 215:
            addr, length = args[0], args[1]
            try:
                uc.mem_unmap(addr, (length + PAGE - 1) & ~(PAGE - 1))
            except UcError:
                return -22
            self.regions.pop(addr, None)
            return 0
        if nr == 233:
            return 0
        return ENOSYS

    def run(self, max_insns=5_000_000):
        try:
            self.uc.reg_write(self.REG["sp"], self.sp)
            self.uc.reg_write(self.REG["x19"], self.sp)  # _start convention: x19 = initial sp
            self.uc.emu_start(self.entry, 0, count=max_insns)
        except UcError as e:
            self.fault = f"UcError at pc=0x{self.uc.reg_read(self.REG['pc']):x}: {e}"
        if self.exit_code is None and self.fault is None:
            self.fault = "program did not exit within instruction budget"
        return self.exit_code, self.fault


def main(argv):
    if len(argv) < 3:
        print(__doc__)
        return 2
    arch, path = argv[1], argv[2]
    if arch not in ("aarch64", "riscv64"):
        print("arch must be aarch64 or riscv64")
        return 2
    h = Harness(arch, path, trace_insns="--trace-insns" in argv)
    print(f"entry=0x{h.entry:x} loads={[(hex(a), n, f) for a, n, f in h.loads]}")
    code, fault = h.run()
    print(f"SYSCALLS={len(h.log)} EXIT={code} FAULT={fault}")
    unsupported = [e for e in h.log if e[3] == ENOSYS]
    if fault or unsupported or code is None:
        return 1
    print(f"exit_status_of_emulated_program={code}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
