#!/usr/bin/env python3
"""Generate the Phase-2 scheduler runtime helper byte arrays for
`src/async_scheduler_x86.rs` and verify them with objdump."""
import sys
sys.path.insert(0, "/home/user/golda67/tools")
from xenc import Asm, JNS, JS, JAE, JB, JE, JNE, verify


def spawn():
    a = Asm()
    a.mov_reg_mem("rcx", "r10", 0)          # rcx = task_count
    a.cmp_reg_imm("rcx", 256)
    a.jcc(JAE, "full")
    a.mov_reg_reg("rax", "rcx")            # handle = task_count
    a.inc_mem("r10", 0)                     # task_count++
    a.lea_reg_mem("r8", "r10", 0x20)        # r8 = task table base
    a.mov_reg_reg("r9", "rcx")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")               # r8 += handle*32
    a.mov_mem_reg("r8", 8, "rsi")           # value
    a.mov_mem_reg("r8", 0x10, "rdi")        # ready_after
    a.mov_mem_imm("r8", 0, 1)               # state = pending
    a.mov_mem_imm("r8", 0x18, 0)            # poll_count = 0
    a.ret()
    a.label("full")
    a.mov_reg_imm("rax", -1)
    a.ret()
    return a.finalize()


def poll():
    a = Asm()
    a.cmp_reg_imm("rdi", 0)
    a.jcc(JS, "ret0")                       # negative handle -> 0
    a.mov_reg_mem("rcx", "r10", 0)          # task_count
    a.cmp_reg_reg("rdi", "rcx")
    a.jcc(JAE, "ret0")                      # handle >= task_count -> 0
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rdi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)           # state
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "ready")                     # already ready -> 1
    a.inc_mem("r8", 0x18)                    # poll_count++
    a.inc_mem("r10", 0x18)                   # total_polls++
    a.mov_reg_mem("rax", "r8", 0x18)        # poll_count
    a.mov_reg_mem("rcx", "r8", 0x10)        # ready_after
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "ret0")                       # not ready -> 0
    a.mov_mem_imm("r8", 0, 3)               # state = done
    a.label("ready")
    a.mov_reg_imm("rax", 1)
    a.ret()
    a.label("ret0")
    a.mov_reg_imm("rax", 0)
    a.ret()
    return a.finalize()


def value():
    a = Asm()
    a.cmp_reg_imm("rdi", 0)
    a.jcc(JS, "ret0")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rdi", "rcx")
    a.jcc(JAE, "ret0")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rdi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)           # state
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "loadval")                   # ready -> load value
    a.mov_reg_imm("rax", 0)
    a.ret()
    a.label("loadval")
    a.mov_reg_mem("rax", "r8", 8)           # value
    a.ret()
    a.label("ret0")
    a.mov_reg_imm("rax", 0)
    a.ret()
    return a.finalize()


def yield_():
    a = Asm()
    a.mov_reg_mem("rax", "r10", 8)          # run_active
    a.cmp_reg_imm("rax", 0)
    a.jcc(JE, "ret0")
    a.inc_mem("r10", 0x10)                   # yield_count++
    a.mov_reg_imm("rax", 1)
    a.ret()
    a.label("ret0")
    a.mov_reg_imm("rax", 0)
    a.ret()
    return a.finalize()


def select_body(a, handle_reg):
    """Shared poll-one-task body for select2/select3. handle_reg in rdi/rsi/rdx."""
    a.cmp_reg_imm(handle_reg, 0)
    a.jcc(JS, "next")                       # negative -> skip this handle
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg(handle_reg, "rcx")
    a.jcc(JAE, "next")                      # out of range -> skip
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", handle_reg)
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)           # state
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "ready")                     # already ready
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "next")                       # not ready -> skip
    a.mov_mem_imm("r8", 0, 3)               # state = done
    a.label("ready")
    return a


def select2():
    a = Asm()
    # poll a (rdi); ready -> 0
    a.cmp_reg_imm("rdi", 0)
    a.jcc(JS, "pollb")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rdi", "rcx")
    a.jcc(JAE, "pollb")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rdi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "readya")
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "pollb")
    a.mov_mem_imm("r8", 0, 3)
    a.label("readya")
    a.mov_reg_imm("rax", 0)
    a.ret()
    # poll b (rsi); ready -> 1
    a.label("pollb")
    a.cmp_reg_imm("rsi", 0)
    a.jcc(JS, "retall")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rsi", "rcx")
    a.jcc(JAE, "retall")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rsi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "readyb")
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "retall")
    a.mov_mem_imm("r8", 0, 3)
    a.label("readyb")
    a.mov_reg_imm("rax", 1)
    a.ret()
    a.label("retall")
    a.mov_reg_imm("rax", -1)
    a.ret()
    return a.finalize()


def select3():
    a = Asm()
    # poll a (rdi); ready -> 0
    a.cmp_reg_imm("rdi", 0)
    a.jcc(JS, "pollb")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rdi", "rcx")
    a.jcc(JAE, "pollb")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rdi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "readya")
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "pollb")
    a.mov_mem_imm("r8", 0, 3)
    a.label("readya")
    a.mov_reg_imm("rax", 0)
    a.ret()
    # poll b (rsi); ready -> 1
    a.label("pollb")
    a.cmp_reg_imm("rsi", 0)
    a.jcc(JS, "pollc")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rsi", "rcx")
    a.jcc(JAE, "pollc")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rsi")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "readyb")
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "pollc")
    a.mov_mem_imm("r8", 0, 3)
    a.label("readyb")
    a.mov_reg_imm("rax", 1)
    a.ret()
    # poll c (rdx); ready -> 2
    a.label("pollc")
    a.cmp_reg_imm("rdx", 0)
    a.jcc(JS, "retall")
    a.mov_reg_mem("rcx", "r10", 0)
    a.cmp_reg_reg("rdx", "rcx")
    a.jcc(JAE, "retall")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rdx")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)
    a.cmp_reg_imm("rax", 2)
    a.jcc(JAE, "readyc")
    a.inc_mem("r8", 0x18)
    a.inc_mem("r10", 0x18)
    a.mov_reg_mem("rax", "r8", 0x18)
    a.mov_reg_mem("rcx", "r8", 0x10)
    a.cmp_reg_reg("rax", "rcx")
    a.jcc(JB, "retall")
    a.mov_mem_imm("r8", 0, 3)
    a.label("readyc")
    a.mov_reg_imm("rax", 2)
    a.ret()
    a.label("retall")
    a.mov_reg_imm("rax", -1)
    a.ret()
    return a.finalize()


def run():
    a = Asm()
    a.mov_mem_imm("r10", 8, 1)             # run_active = 1
    a.mov_reg_imm("r11", 1)                # changed = 1
    a.label("loop")
    a.cmp_reg_imm("r11", 0)
    a.jcc(JE, "done")
    a.mov_reg_imm("r11", 0)                # changed = 0
    a.mov_reg_imm("rcx", 0)                # i = 0
    a.label("pass")
    a.mov_reg_mem("rdx", "r10", 0)         # task_count
    a.cmp_reg_reg("rcx", "rdx")
    a.jcc(JAE, "endpass")
    a.lea_reg_mem("r8", "r10", 0x20)
    a.mov_reg_reg("r9", "rcx")
    a.shl_reg_imm("r9", 5)
    a.add_reg_reg("r8", "r9")
    a.mov_reg_mem("rax", "r8", 0)          # state
    a.cmp_reg_imm("rax", 1)
    a.jcc(JNE, "next")                      # not pending -> skip
    a.inc_mem("r8", 0x18)                   # poll_count++
    a.inc_mem("r10", 0x18)                  # total_polls++
    a.mov_reg_mem("rax", "r8", 0x18)        # poll_count
    a.mov_reg_mem("rsi", "r8", 0x10)        # ready_after (rsi, not rcx)
    a.cmp_reg_reg("rax", "rsi")
    a.jcc(JB, "next")                       # not ready -> skip
    a.mov_reg_imm("r11", 1)                 # changed = 1
    a.mov_mem_imm("r8", 0, 3)               # state = done
    a.label("next")
    a.inc_reg("rcx")                        # i++
    a.jmp("pass")
    a.label("endpass")
    a.jmp("loop")
    a.label("done")
    a.mov_mem_imm("r10", 8, 0)             # run_active = 0
    a.mov_reg_mem("rax", "r10", 0)         # task_count
    a.ret()
    return a.finalize()


HELPERS = {
    "SPAWN": spawn, "POLL": poll, "VALUE": value, "YIELD": yield_,
    "SELECT2": select2, "SELECT3": select3, "RUN": run,
}


def to_rust(name, code):
    body = ",\n".join(
        ", ".join(str(b) for b in code[i:i + 7]) for i in range(0, len(code), 7))
    return "const %s: &[u8] = &[\n    %s\n];\n" % (name, body)


if __name__ == "__main__":
    rust = []
    for name, fn in HELPERS.items():
        code = fn()
        verify(name, code)
        rust.append(to_rust(name, code))
    open("/tmp/sched_helpers.rs", "w").write("\n".join(rust))
    print("\n=== RUST OUTPUT written to /tmp/sched_helpers.rs ===")
