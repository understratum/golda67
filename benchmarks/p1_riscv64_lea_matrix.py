"""Unicorn RISC-V matrix for SirExpr::Lea (P1 phase 4).
Run: python3 benchmarks/p1_riscv64_lea_matrix.py O2 O3   (needs pip: unicorn, capstone)

Caveat (constant folding): `main` calls with constants and O2/O3 fold them, so the
program's entry never runs the Lea body on live input. Therefore the Lea-bearing
callee `f` is located in the emitted ELF (prologue before its `slli`/`add` body) and
executed directly with arbitrary a0/a1 values. Expected values are computed in Python.
"""
import struct, subprocess, sys, capstone as cs
from unicorn import Uc, UC_ARCH_RISCV, UC_MODE_RISCV64, UC_PROT_ALL, UC_HOOK_INTR
from unicorn.riscv_const import UC_RISCV_REG_A0, UC_RISCV_REG_A1, UC_RISCV_REG_A7, UC_RISCV_REG_SP, UC_RISCV_REG_RA
import os, tempfile
def load_elf(path):
    data = open(path, 'rb').read()
    assert data[:4] == b'\x7fELF' and data[4] == 2, 'ELF64 expected'
    entry, = struct.unpack_from('<Q', data, 24)
    phoff, = struct.unpack_from('<Q', data, 32)
    phentsize, phnum = struct.unpack_from('<HH', data, 54)
    segs = []
    for i in range(phnum):
        p_type, p_flags, p_off, p_vaddr, p_paddr, p_filesz, p_memsz, p_align = struct.unpack_from('<IIQQQQQQ', data, phoff + i * phentsize)
        if p_type == 1:  # PT_LOAD
            segs.append((p_vaddr, p_memsz, data[p_off:p_off + p_filesz]))
    return entry, segs

M64 = (1 << 64) - 1
GOLDA = os.environ.get('GOLDA', '/home/user/golda67/target/release/golda')
WORK = tempfile.mkdtemp(prefix='p1_rv64_lea_')
STUB = 0x20000  # `addi a7, zero, 94` ; `ecall` (exit_group, a0 = result)
STUB_BYTES = bytes.fromhex('93080 5e' .replace(' ', '')) if False else struct.pack('<II', 0x05E00893, 0x00000073)

def text_bytes(path):
    entry, segs = load_elf(path)
    v, m, content = segs[0]
    return entry, v, content

def find_lea_callee(path):
    entry, v, content = text_bytes(path)
    md = cs.Cs(cs.CS_ARCH_RISCV, cs.CS_MODE_RISCV64)
    ins = list(md.disasm(content[entry - v:], entry))
    # first `slli a0,a0,N` followed by `add a0,a0,a1`: that is the Lea body (base form)
    for k, i in enumerate(ins):
        if i.mnemonic == 'slli' and i.op_str.startswith('a0, a0,') and k + 1 < len(ins):
            # find the enclosing prologue: nearest preceding `addi sp, sp, -N`
            for j in range(k, -1, -1):
                if ins[j].mnemonic == 'addi' and ins[j].op_str.startswith('sp, sp, -'):
                    return ins[j].address
    return None

def call(path, fn, a0, a1):
    entry, segs = load_elf(path)
    mu = Uc(UC_ARCH_RISCV, UC_MODE_RISCV64)
    lo = min(v for v, _, _ in segs) & ~0xFFF
    hi = (max(v + m for v, m, _ in segs) + 0xFFF) & ~0xFFF
    mu.mem_map(lo, hi - lo, UC_PROT_ALL)
    for v, m, c in segs:
        mu.mem_write(v, c)
    mu.mem_map(0x20000, 0x1000, UC_PROT_ALL)
    mu.mem_write(STUB, STUB_BYTES)
    mu.mem_map(0x7000_0000, 0x10000, UC_PROT_ALL)
    mu.reg_write(UC_RISCV_REG_SP, 0x7000_0000 + 0x10000 - 16)
    mu.reg_write(UC_RISCV_REG_A0, a0 & M64)
    mu.reg_write(UC_RISCV_REG_A1, a1 & M64)
    mu.reg_write(UC_RISCV_REG_RA, STUB)
    st = {'res': None, 'err': None}
    def on_intr(uc, intno, _):
        if uc.reg_read(UC_RISCV_REG_A7) == 94:
            st['res'] = uc.reg_read(UC_RISCV_REG_A0); uc.emu_stop()
        else:
            st['err'] = f'intr {intno}'; uc.emu_stop()
    mu.hook_add(UC_HOOK_INTR, on_intr)
    try:
        mu.emu_start(fn, 0, count=100000)
    except Exception as e:
        st['err'] = st['err'] or str(e)
    return st

# (name, source, expected(a, b))
PROGS = [
 ("shl1",        "fn f(a: int) -> int { return a << 1 }\nfn main() -> int { return f(6) }\n",          lambda a,b: a*2),
 ("shl2_plus_a", "fn f(a: int) -> int { return (a << 2) + a }\nfn main() -> int { return f(6) }\n",    lambda a,b: a*5),
 ("mul3",        "fn f(a: int) -> int { return a * 3 }\nfn main() -> int { return f(6) }\n",          lambda a,b: a*3),
 ("mul5_plus_b", "fn f(a: int, b: int) -> int { return a * 5 + b }\nfn main() -> int { return f(6, 7) }\n", lambda a,b: a*5+b),
 ("mul9",        "fn f(a: int) -> int { return a * 9 }\nfn main() -> int { return f(6) }\n",          lambda a,b: a*9),
 ("mul8",        "fn f(a: int) -> int { return a * 8 }\nfn main() -> int { return f(6) }\n",          lambda a,b: a*8),
]
INPUTS = [(0,0),(1,0),(2,3),(7,-5),(-3,11),(1000,-1),(2**31-1,1),(-2**31,2),(2**40+3,-7),(-(2**40),123456789)]

if __name__ == '__main__':
    total = fails = 0
    for tier in sys.argv[1:] or ['O2','O3']:
        for name, src, exp in PROGS:
            open(f'{WORK}/{name}.gld','w').write(src)
            out = f'{WORK}/{name}_{tier}.x'
            r = subprocess.run([GOLDA,'build','--target','linux-riscv64',f'-{tier}',f'{WORK}/{name}.gld','-o',out],capture_output=True,text=True)
            if r.returncode != 0:
                print(name, tier, 'BUILD_FAIL', r.stdout[-200:], r.stderr[-200:]); fails += 1; continue
            fn = find_lea_callee(out)
            if fn is None:
                print(name, tier, 'NO_LEA_BODY_FOUND'); fails += 1; continue
            bad = []
            for a,b in INPUTS:
                total += 1
                st = call(out, fn, a, b)
                want = exp(a,b) & M64
                if st['res'] is None or st['res'] != want:
                    fails += 1; bad.append((a,b,st['res'],want,st['err']))
            print(f'{name:12s} {tier} fn@{hex(fn)} cases={len(INPUTS)} fails={len(bad)}', bad[:2])
    print(f'TOTAL cases={total} fails={fails}')
