#!/usr/bin/env python3
"""Minimal x86-64 assembler for the Phase-2 scheduler runtime helpers.

Encodes the subset of instructions used by `src/async_scheduler_x86.rs` and
verifies the output with `objdump -D -b binary -m i386:x86-64`.  REX layout:
bit0=W, bit1=R (reg high), bit2=X (SIB.index high), bit3=B (modrm.rm / SIB.base high).
"""
import subprocess
import sys

# Register indices (without REX): 0=rax 1=rcx 2=rdx 3=rbx 4=rsp 5=rbp 6=rsi 7=rdi
REG = {name: i for i, name in enumerate(
    ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi"])}
for i in range(8, 16):
    REG["r%d" % i] = i


def rex(w=0, r=0, x=0, b=0):
    # REX prefix 0100 W R X B : W=bit3(8), R=bit2(4), X=bit1(2), B=bit0(1).
    # REX.W = 0x48, REX.W+B = 0x49, REX.W+X+B = 0x4B, etc.
    v = 0x40
    if w: v |= 8
    if r: v |= 4
    if x: v |= 2
    if b: v |= 1
    return v


def enc_modrm(mod, reg, rm):
    return (mod << 6) | ((reg & 7) << 3) | (rm & 7)


def enc_sib(scale, index, base):
    return ((scale & 3) << 6) | ((index & 7) << 3) | (base & 7)


def mem_operand(base, disp):
    """Return (mod, rm, sib_or_None, rex_b, extra_bytes) for a memory operand."""
    if base is None:
        if disp == 0:
            return 0, 0, None, 0, b""           # [disp32=0]
        if -128 <= disp < 128:
            return 1, 0, None, 0, bytes([disp & 0xFF])  # [disp8]
        return 2, 0, None, 0, disp.to_bytes(4, "little", signed=False)  # [disp32]
    b = REG[base]
    need_b = b >= 8
    base_field = b & 7
    if disp == 0:
        if base_field == 0:
            # mod=00 rm=000 is [disp32]; use SIB with base=rax/r8
            return 0, 4, enc_sib(0, 4, 0), need_b, b""  # [base]
        return 0, base_field, None, need_b, b""  # [base]
    if -128 <= disp < 128:
        return 1, base_field, None, need_b, bytes([disp & 0xFF])  # [base+disp8]
    return 2, base_field, None, need_b, disp.to_bytes(4, "little", signed=False)  # [base+disp32]


class Asm:
    def __init__(self):
        self.buf = bytearray()
        self.labels = {}
        self.jumps = []  # (patch_pos, label)

    def label(self, name):
        self.labels[name] = len(self.buf)

    def emit(self, *bs):
        for b in bs:
            if isinstance(b, (bytes, bytearray)):
                self.buf.extend(b)
            else:
                self.buf.append(b)

    @staticmethod
    def _idx(reg):
        return REG[reg] if isinstance(reg, str) else reg

    def _rex(self, w, src_reg, dst_mem_base):
        r = 1 if (src_reg is not None and self._idx(src_reg) >= 8) else 0
        b = 1 if (dst_mem_base is not None and self._idx(dst_mem_base) >= 8) else 0
        return rex(w=w, r=r, b=b)

    def mov_reg_reg(self, dst, src):
        # mov r/m64, r64 : 89 /r  (dst=r/m, src=reg)
        dst, src = self._idx(dst), self._idx(src)
        rx = self._rex(1, src, dst)
        self.emit(rx, 0x89, enc_modrm(3, src & 7, dst & 7))

    def mov_reg_mem(self, dst, base, disp):
        # mov r64, r/m64 : 8B /r  (dst=reg, src=r/m)
        dst = self._idx(dst)
        mod, rm, sib, nb, extra = mem_operand(base, disp)
        rx = rex(1, r=1 if dst >= 8 else 0, b=1 if nb else 0)
        self.emit(rx, 0x8B, enc_modrm(mod, dst & 7, rm))
        if sib is not None:
            self.emit(sib)
        self.emit(extra)

    def mov_mem_reg(self, base, disp, src):
        # mov r/m64, r64 : 89 /r
        src = self._idx(src)
        mod, rm, sib, nb, extra = mem_operand(base, disp)
        rx = rex(1, r=1 if src >= 8 else 0, b=1 if nb else 0)
        self.emit(rx, 0x89, enc_modrm(mod, src & 7, rm))
        if sib is not None:
            self.emit(sib)
        self.emit(extra)

    def mov_mem_imm(self, base, disp, imm):
        # mov r/m64, imm32 : C7 /0
        mod, rm, sib, nb, extra = mem_operand(base, disp)
        rx = rex(1, b=1 if nb else 0)
        self.emit(rx, 0xC7, enc_modrm(mod, 0, rm))
        if sib is not None:
            self.emit(sib)
        self.emit(extra)
        self.emit(imm.to_bytes(4, "little", signed=True))

    def mov_reg_imm(self, reg, imm):
        # mov r64, imm32 : C7 /0 (register is the r/m operand; reg field = /0)
        reg = self._idx(reg)
        rx = rex(1, b=1 if reg >= 8 else 0)
        self.emit(rx, 0xC7, enc_modrm(3, 0, reg & 7))
        self.emit(imm.to_bytes(4, "little", signed=True))

    def cmp_reg_imm(self, reg, imm):
        # cmp r/m64, imm32 : 81 /7 (register is the r/m operand; reg field = /7)
        reg = self._idx(reg)
        rx = rex(1, b=1 if reg >= 8 else 0)
        self.emit(rx, 0x81, enc_modrm(3, 7, reg & 7))
        self.emit(imm.to_bytes(4, "little", signed=True))

    def cmp_reg_reg(self, rmod, reg):
        # cmp r/m64, r64 : 39 /r  (rmod - reg)
        rmod, reg = self._idx(rmod), self._idx(reg)
        rx = rex(1, r=1 if reg >= 8 else 0, b=1 if rmod >= 8 else 0)
        self.emit(rx, 0x39, enc_modrm(3, reg & 7, rmod & 7))

    def lea_reg_mem(self, dst, base, disp):
        # lea r64, r/m64 : 8D /r
        dst = self._idx(dst)
        mod, rm, sib, nb, extra = mem_operand(base, disp)
        rx = rex(w=0, r=1 if dst >= 8 else 0, b=1 if nb else 0)
        self.emit(rx, 0x8D, enc_modrm(mod, dst & 7, rm))
        if sib is not None:
            self.emit(sib)
        self.emit(extra)

    def inc_mem(self, base, disp):
        # inc r/m64 : FF /0
        mod, rm, sib, nb, extra = mem_operand(base, disp)
        rx = rex(1, b=1 if nb else 0)
        self.emit(rx, 0xFF, enc_modrm(mod, 0, rm))
        if sib is not None:
            self.emit(sib)
        self.emit(extra)

    def shl_reg_imm(self, reg, imm):
        # shl r64, imm8 : C1 /6 (register is the r/m operand; reg field = /6)
        reg = self._idx(reg)
        rx = rex(1, b=1 if reg >= 8 else 0)
        self.emit(rx, 0xC1, enc_modrm(3, 6, reg & 7))
        self.emit(imm & 0xFF)

    def add_reg_reg(self, dst, src):
        # add r/m64, r64 : 01 /r
        dst, src = self._idx(dst), self._idx(src)
        rx = rex(1, r=1 if src >= 8 else 0, b=1 if dst >= 8 else 0)
        self.emit(rx, 0x01, enc_modrm(3, src & 7, dst & 7))

    def inc_reg(self, reg):
        # inc r64 : FF /0 with reg as r/m (reg field = /0, rm field = register)
        reg = self._idx(reg)
        rx = rex(1, b=1 if reg >= 8 else 0)
        self.emit(rx, 0xFF, enc_modrm(3, 0, reg & 7))

    def jmp(self, label):
        p = len(self.buf)
        self.emit(0xE9, 0, 0, 0, 0)
        self.jumps.append((p, label, 5))

    def jcc(self, opcode, label):
        p = len(self.buf)
        self.emit(0x0F, opcode, 0, 0, 0, 0)
        self.jumps.append((p, label, 6))

    def ret(self):
        self.emit(0xC3)

    def finalize(self):
        for p, label, size in self.jumps:
            target = self.labels[label]
            disp = target - (p + size)
            off = 1 if size == 5 else 2  # jmp: disp at p+1; jcc: 0F op at p,p+1, disp at p+2
            self.buf[p + off:p + off + 4] = disp.to_bytes(4, "little", signed=True)
        return bytes(self.buf)


# Conditional jump opcodes
JNS, JS, JAE, JB, JE, JNE = 0x89, 0x88, 0x83, 0x82, 0x84, 0x85


def verify(name, code):
    open("/tmp/_sched.bin", "wb").write(code)
    out = subprocess.run(
        ["objdump", "-D", "-b", "binary", "-m", "i386:x86-64", "/tmp/_sched.bin"],
        capture_output=True, text=True).stdout
    print("=== %s (%d bytes) ===" % (name, len(code)))
    print(out)
    return code


if __name__ == "__main__":
    verify("mov [r8],1 ; ret", Asm().emit and b"")  # placeholder
