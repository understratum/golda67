#!/usr/bin/env python3
"""Differential x86-64 native/bare-metal instruction emulation (requires unicorn).

Run: PYTHONPATH=/path/to/unicorn python3 tests/optimizer_baremetal_emulation.py \
       /path/to/before/golda /path/to/after/golda
Not a boot, firmware, physical-hardware, interrupt-controller, MMIO or real Windows test.
"""
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from unicorn import Uc, UcError, UC_ARCH_X86, UC_MODE_64, UC_HOOK_CODE, UC_HOOK_INSN, UC_HOOK_MEM_WRITE
from unicorn.x86_const import (UC_X86_REG_RDI, UC_X86_REG_RSP, UC_X86_REG_RAX,
    UC_X86_REG_RCX, UC_X86_REG_RDX, UC_X86_REG_R8, UC_X86_REG_R9,
    UC_X86_REG_RSI, UC_X86_REG_RBP, UC_X86_REG_R12, UC_X86_REG_R13,
    UC_X86_INS_SYSCALL, UC_X86_INS_IN, UC_X86_INS_OUT)

CASES = [
    ("commuted", "fn f(a: int, b: int) -> int { let x = (a + 7) * (b + 3); let y = (b + 3) * (a + 7); return x + y + (a - b) } fn main() -> int { return f(@black_box(5), @black_box(2)) }", 123, b""),
    ("bitwise", "fn f(a: int, b: int) -> int { let x = (a * 5) + b; let y = b + (a * 5); return (x ^ y) + ((a & b) | (a ^ b)) } fn main() -> int { return f(@black_box(5), @black_box(2)) }", 7, b""),
    ("loop", "fn f(a: int, b: int) -> int { let mut x = a; let mut i = 0; while i < 4 { x = x + b + i; i += 1 } return x } fn main() -> int { return f(@black_box(5), @black_box(2)) }", 19, b""),
    ("branch", "fn f(a: int, b: int) -> int { if a > b { return ((a + b) * 3) - b } else { return ((b + a) * 3) - a } } fn main() -> int { return f(@black_box(5), @black_box(2)) }", 19, b""),
    ("termination", "fn fail() -> int { @unreachable(); return 7 } fn main() -> int { return fail() * 0 }", 101, b""),
    ("effects", 'fn emit() -> int { println("effect"); return 7 } fn main() -> int { return emit() * 0 }', 0, b"effect\n"),
    ("integer_output", 'fn main() -> int { println(@black_box(-12345)); return 7 }', 7, b"-12345\n"),
    ("irq_shadow", "irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 } fn main() -> int { let g = irq_claim(Gic); irq_enable(g, 2); irq_ack(g); irq_release(g); return 42 }", 42, b""),
    ("empty_output", 'fn main() -> int { print(""); println("ok"); return 0 }', 0, b"ok\n"),
]


def run_baremetal(data, probe_uart=False, probe_irq=False):
    if data[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H", data, 18)[0] != 62:
        raise AssertionError("expected little-endian x86-64 ELF")
    entry = struct.unpack_from("<Q", data, 24)[0]
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phsize, phnum = struct.unpack_from("<HH", data, 54)
    machine = Uc(UC_ARCH_X86, UC_MODE_64)
    loads = []
    for i in range(phnum):
        typ, _flags, offset, addr, _phys, size, memsz, _alignment = struct.unpack_from("<IIQQQQQQ", data, phoff + i * phsize)
        if typ == 3:
            raise AssertionError("bare-metal ELF has a dynamic interpreter")
        if typ != 1 or not memsz:
            continue
        if size > memsz or offset + size > len(data) or memsz > 512 * 1024 * 1024:
            raise AssertionError("invalid ELF segment")
        lo, hi = addr & ~4095, (addr + memsz + 4095) & ~4095
        machine.mem_map(lo, hi - lo)
        loads.append((offset, addr, size))
        if size:
            machine.mem_write(addr, data[offset:offset + size])
    machine.mem_map(0x20000000, 0x200000)
    machine.reg_write(UC_X86_REG_RSP, 0x201ff000)
    output = bytearray()
    irq_writes = []
    if probe_irq:
        def irq_write(_uc, _access, address, size, value, _user):
            irq_writes.append((address, size, value))
        # IRQ is currently a compiler BSS shadow, not real MMIO.
        machine.hook_add(UC_HOOK_MEM_WRITE, irq_write, None, 0x1402008, 0x1402017)
    state = {"halt": False, "exit": None, "halt_addr": None}
    def on_code(uc, addr, _size, _user):
        if bytes(uc.mem_read(addr, 4)) == b"\xfb\xf4\xeb\xfe":
            state["exit"] = uc.reg_read(UC_X86_REG_RDI)
            state["halt"] = True
            state["halt_addr"] = addr
            uc.emu_stop()
    def on_syscall(_uc, _user):
        raise AssertionError("bare-metal path executed syscall")
    def on_in(_uc, port, size, _user):
        if (port, size) != (0x3fd, 1):
            raise AssertionError(f"unexpected IN port {port:#x} width {size}")
        return 0x20  # UART transmit-ready
    def on_out(_uc, port, size, value, _user):
        if (port, size) != (0x3f8, 1):
            raise AssertionError(f"unexpected OUT port {port:#x} width {size}")
        output.append(value & 255)
    machine.hook_add(UC_HOOK_CODE, on_code)
    machine.hook_add(UC_HOOK_INSN, on_syscall, None, 1, 0, UC_X86_INS_SYSCALL)
    machine.hook_add(UC_HOOK_INSN, on_in, None, 1, 0, UC_X86_INS_IN)
    machine.hook_add(UC_HOOK_INSN, on_out, None, 1, 0, UC_X86_INS_OUT)
    machine.emu_start(entry, 0, count=1_000_000)
    if not state["halt"]:
        raise AssertionError("bare-metal entry did not reach expected halt stub within instruction budget")
    result = state["exit"], bytes(output)
    if probe_irq and irq_writes != [(0x1402008, 8, 2), (0x1402010, 8, 0)]:
        raise AssertionError(f"unexpected IRQ shadow register writes: {irq_writes!r}")
    if probe_uart:
        # Directly call the emitted UART helper, including an empty write whose
        # pointer is deliberately unmapped. Source-level print("") may be elided.
        signature = bytes.fromhex("55 48 89 e5 41 54 41 55 49 89 f4 49 89 d5 4d 85 ed 74")
        offset = data.find(signature)
        matches = [addr + offset - start for start, addr, size in loads if start <= offset < start + size]
        if offset < 0 or len(matches) != 1:
            raise AssertionError("corrected UART helper not found uniquely")
        helper = matches[0]
        halt_addr = state["halt_addr"]
        for payload in (b"", b"x", b"uart output\n"):
            output.clear()
            state["halt"] = False
            stack = 0x201fe000
            machine.mem_write(stack, struct.pack("<Q", halt_addr))
            pointer = 0xdead00000000 if not payload else 0x20010000
            if payload: machine.mem_write(pointer, payload)
            for reg, value in ((UC_X86_REG_RSP, stack), (UC_X86_REG_RDI, 1),
                               (UC_X86_REG_RSI, pointer), (UC_X86_REG_RDX, len(payload)),
                               (UC_X86_REG_RBP, 0x1234), (UC_X86_REG_R12, 0x2345), (UC_X86_REG_R13, 0x3456)):
                machine.reg_write(reg, value)
            machine.emu_start(helper, 0, count=10000)
            if not state["halt"] or bytes(output) != payload:
                raise AssertionError(f"direct UART write incorrect: {payload!r} -> {bytes(output)!r}")
            for reg, value in ((UC_X86_REG_RSP, stack+8), (UC_X86_REG_RBP, 0x1234),
                               (UC_X86_REG_R12, 0x2345), (UC_X86_REG_R13, 0x3456)):
                if machine.reg_read(reg) != value: raise AssertionError("UART failed to restore a callee-saved register or stack")
    return result


def run_windows_emulated(data, wait_hook=None):
    # Minimal PE32+ mapping and only the kernel32 calls used by these cases.
    # This is NOT Windows and cannot validate the OS loader/ABI in general.
    if data[:2] != b"MZ":
        raise AssertionError("expected PE")
    pe = struct.unpack_from("<I", data, 0x3c)[0]
    if data[pe:pe+4] != b"PE\0\0" or struct.unpack_from("<H", data, pe+4)[0] != 0x8664:
        raise AssertionError("expected x86-64 PE")
    nsects = struct.unpack_from("<H", data, pe+6)[0]
    optsize = struct.unpack_from("<H", data, pe+20)[0]
    opt = pe+24
    if struct.unpack_from("<H", data, opt)[0] != 0x20b:
        raise AssertionError("expected PE32+")
    base = struct.unpack_from("<Q", data, opt+24)[0]
    entry = base + struct.unpack_from("<I", data, opt+16)[0]
    image_size = struct.unpack_from("<I", data, opt+56)[0]
    headers_size = struct.unpack_from("<I", data, opt+60)[0]
    if image_size > 512*1024*1024 or headers_size > len(data):
        raise AssertionError("invalid PE image size")
    machine = Uc(UC_ARCH_X86, UC_MODE_64)
    machine.mem_map(base, (image_size+4095)&~4095)
    machine.mem_write(base, data[:headers_size])
    for i in range(nsects):
        section = opt+optsize+40*i
        virtual_size, virtual_addr, raw_size, raw_offset = struct.unpack_from("<IIII", data, section+8)
        if virtual_addr + max(virtual_size, raw_size) > image_size or raw_offset+raw_size > len(data):
            raise AssertionError("invalid PE section")
        if raw_size:
            machine.mem_write(base+virtual_addr, data[raw_offset:raw_offset+raw_size])
    stub_base = 0x180000000
    machine.mem_map(stub_base, 0x10000)
    machine.mem_map(0x20000000, 0x200000)
    machine.reg_write(UC_X86_REG_RSP, 0x201ff008)
    def read_cstr(addr):
        result = bytearray()
        for i in range(512):
            b = bytes(machine.mem_read(addr+i, 1))
            if b == b"\0": return result.decode("ascii")
            result.extend(b)
        raise AssertionError("unterminated PE import")
    imported = {}
    desc = struct.unpack_from("<I", data, opt+120)[0]
    for _ in range(128):
        first, _, _, name, thunk = struct.unpack("<IIIII", machine.mem_read(base+desc, 20))
        if not (first or name or thunk): break
        if read_cstr(base+name).lower() != "kernel32.dll":
            raise AssertionError("unexpected import DLL")
        first = first or thunk
        for i in range(1024):
            address = struct.unpack("<Q", machine.mem_read(base+first+8*i, 8))[0]
            if not address: break
            if address >> 63: raise AssertionError("ordinal import unsupported")
            symbol = read_cstr(base+address+2)
            stub = stub_base + len(imported)*16
            imported[stub] = symbol
            machine.mem_write(stub, b"\xc3")
            machine.mem_write(base+thunk+8*i, struct.pack("<Q", stub))
        else: raise AssertionError("too many imports")
        desc += 20
    else: raise AssertionError("too many import descriptors")
    output = bytearray()
    state = {"exit": None}
    def on_code(uc, address, _size, _data):
        symbol = imported.get(address)
        if symbol is None: return
        rcx, rdx = uc.reg_read(UC_X86_REG_RCX), uc.reg_read(UC_X86_REG_RDX)
        if symbol == "ExitProcess":
            state["exit"] = rcx & 0xffffffff
            uc.emu_stop()
        elif symbol == "GetStdHandle":
            uc.reg_write(UC_X86_REG_RAX, 1)
        elif symbol == "WaitForMultipleObjects" and wait_hook is not None:
            count, wait_all, timeout = rcx, uc.reg_read(UC_X86_REG_R8), uc.reg_read(UC_X86_REG_R9)
            if count != 1 or wait_all != 0 or timeout not in (0, 1):
                raise AssertionError(f"unexpected wait arguments: {count}, {wait_all}, {timeout}")
            handle = struct.unpack("<Q", uc.mem_read(rdx, 8))[0]
            uc.reg_write(UC_X86_REG_RAX, wait_hook(handle, timeout))
        elif symbol == "WriteFile":
            length, written = uc.reg_read(UC_X86_REG_R8), uc.reg_read(UC_X86_REG_R9)
            if rcx != 1 or length > 65536: raise AssertionError("unexpected WriteFile")
            output.extend(bytes(uc.mem_read(rdx, length)))
            if written: uc.mem_write(written, struct.pack("<I", length))
            uc.reg_write(UC_X86_REG_RAX, 1)
        else:
            raise AssertionError(f"unimplemented Windows API in emulator: {symbol}")
    machine.hook_add(UC_HOOK_CODE, on_code)
    machine.emu_start(entry, 0, count=1_000_000)
    if state["exit"] is None:
        raise AssertionError("PE entry did not call ExitProcess within budget")
    return state["exit"], bytes(output)


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    compilers = [Path(arg).resolve(strict=True) for arg in sys.argv[1:]]
    differences = []
    with tempfile.TemporaryDirectory(prefix="golda-baremetal-diff-") as tmp:
        tmp = Path(tmp)
        for name, source, expected_code, expected_output in CASES:
            src = tmp / "case.gld"
            src.write_text(source)
            for tier in range(4):
                observations = []
                for compiler in compilers:
                    outputs = []
                    for target in ("linux-x86_64", "windows-x86_64", "baremetal"):
                        output = tmp / (target + (".exe" if target.startswith("windows") else ".elf"))
                        subprocess.run([str(compiler), "build", "-O" + str(tier), str(src), "--target", target, "-o", str(output)], check=True, capture_output=True, timeout=30)
                        data = output.read_bytes()
                        if target.startswith("windows"):
                            try:
                                result = run_windows_emulated(data)
                            except UcError as error:
                                result = ("emulator_error", str(error))
                        elif target == "baremetal":
                            try:
                                result = run_baremetal(data, probe_uart=(compiler == compilers[1] and name == "effects"), probe_irq=(name == "irq_shadow"))
                            except UcError as error:
                                result = ("emulator_error", str(error))
                        else:
                            run = subprocess.run([str(output)], capture_output=True, timeout=10)
                            if run.stderr:
                                raise AssertionError(f"unexpected stderr: {run.stderr!r}")
                            result = (run.returncode, run.stdout)
                        outputs.append((target, result))
                    observations.append(outputs)
                for target, result in observations[1]:
                    if result != (expected_code, expected_output):
                        raise AssertionError(f"after: {name} O{tier} {target}: expected {(expected_code, expected_output)!r}, got {result!r}")
                if observations[0] != observations[1]:
                    differences.append((name, tier, observations))
                    print(f"DIFF {name} O{tier}: before={observations[0]!r}; after={observations[1]!r}", flush=True)
                else:
                    for target, result in observations[0]:
                        if result != (expected_code, expected_output):
                            raise AssertionError(f"shared incorrect result: {name} O{tier} {target}: {result!r}")
                    print(f"ok {name} O{tier}: Linux native + bare-metal/Windows instruction emulation", flush=True)
    print(f"completed: {len(CASES)*4} cases, {len(differences)} before/after differences (shown above)")

if __name__ == "__main__":
    main()
