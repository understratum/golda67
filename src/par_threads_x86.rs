//! Phase-6 (6a): deterministic multi-core primitives — hand-encoded x86-64
//! runtime helpers. No host compiler/runtime is invoked by generated programs;
//! these helpers are emitted into `.text` and use raw Linux syscalls.
//!
//! Design: **deterministic multi-core via processes, not threads.** We use
//! `fork(2)` to spawn independent worker processes (each gets its own private
//! copy of the address space and its own kernel-provided stack — no manual
//! stack setup, no shared-scheduler contention), a `mmap(2)` MAP_SHARED
//! anonymous region for partial results, and `waitpid(2)` as the deterministic
//! join barrier. Because every worker computes a *fixed, index-partitioned*
//! chunk and the parent combines partials in a *fixed order*, the result is
//! identical regardless of how many workers run or how the kernel schedules
//! them. This preserves Golda's determinism guarantee (see the E0303 parallel
//! purity check) while gaining real multi-core wall-clock scaling.
//!
//! Why fork and not `clone(2)` threads: `fork` children are separate
//! processes, so each gets a fresh stack automatically and `exit_group` in a
//! child only terminates that child. Threads would share the scheduler BSS
//! state (contention + non-determinism) and require hand-rolled per-thread
//! stacks. For a *deterministic compute* model, processes are strictly
//! simpler and safer.
//!
//! Helpers receive arguments in the SysV AMD64 register ABI and return results
//! in `rax`. They use only caller-saved registers.
//!
//! Byte sequences below are plain data; the encodings were cross-checked against
//! `objdump -D -b binary -m i386:x86-64`.

/// Emits the raw x86-64 bytes for a Phase-6 runtime helper.
pub(crate) fn helper(name: &str) -> Vec<u8> {
    match name {
        "__rt_sched_mmap" => MMAP.to_vec(),
        "__rt_sched_fork" => FORK.to_vec(),
        "__rt_sched_wait" => WAIT.to_vec(),
        "__rt_sched_load" => LOAD.to_vec(),
        "__rt_sched_store" => STORE.to_vec(),
        other => panic!("unknown par-thread helper {other}"),
    }
}

// ---- __rt_sched_mmap: rdi = len (bytes) -> rax = ptr | -1 (MAP_FAILED) -----
// mmap(0, len, PROT_READ|PROT_WRITE, MAP_SHARED|MAP_ANONYMOUS, -1, 0).
// Shared anonymous mapping: writes by forked children are visible to the
// parent. Syscall ABI: args live in rdi,rsi,rdx,r10,r8,r9 (rcx is clobbered by
// `syscall`). rdi=len -> rsi; addr=0 -> rdi; prot=3 -> rdx; flags=0x21 -> r10;
// fd=-1 -> r8; offset=0 -> r9.
const MMAP: &[u8] = &[
    0x48, 0x89, 0xFE,             // mov rsi, rdi          (len)
    0x31, 0xFF,                   // xor edi, edi          (addr = 0)
    0xBA, 0x03, 0x00, 0x00, 0x00, // mov edx, 3           (PROT_READ|PROT_WRITE)
    0x41, 0xBA, 0x21, 0x00, 0x00, 0x00, // mov r10d, 0x21  (MAP_SHARED|MAP_ANONYMOUS)
    0x49, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF, // mov r8, -1     (fd)
    0x45, 0x31, 0xC9,             // xor r9d, r9d          (offset = 0)
    0xB8, 0x09, 0x00, 0x00, 0x00, // mov eax, 9           (sys_mmap)
    0x0F, 0x05,                   // syscall
    0xC3,                         // ret
];

// ---- __rt_sched_fork: () -> rax = pid in parent, 0 in child ---------------
// fork(2): the child continues executing right after the syscall with rax=0;
// the parent receives the child pid.
const FORK: &[u8] = &[
    0xB8, 0x39, 0x00, 0x00, 0x00, // mov eax, 57           (sys_fork)
    0x0F, 0x05,                   // syscall
    0xC3,                         // ret
];

// ---- __rt_sched_wait: () -> rax = reaped pid | -1 (none/error) -----------
// wait4(-1, NULL, 0, NULL): reap any child. The raw syscall is wait4 (61);
// `waitpid` is a libc wrapper over it. Syscall ABI args: rdi=pid, rsi=status,
// rdx=options, r10=rusage (rcx is clobbered by `syscall`). The parent calls
// this once per spawned worker; this is the deterministic join barrier.
const WAIT: &[u8] = &[
    0xB8, 0x3D, 0x00, 0x00, 0x00, // mov eax, 61           (sys_wait4)
    0x48, 0xC7, 0xC7, 0xFF, 0xFF, 0xFF, 0xFF, // mov rdi, -1  (pid = -1, any child)
    0x31, 0xF6,                   // xor esi, esi          (status buf = NULL)
    0x31, 0xD2,                   // xor edx, edx          (options = 0)
    0x49, 0xC7, 0xC2, 0x00, 0x00, 0x00, 0x00, // mov r10, 0   (rusage = NULL)
    0x0F, 0x05,                   // syscall
    0xC3,                         // ret
];

// ---- __rt_sched_load: rdi = ptr -> rax = qword at [ptr] -------------------
const LOAD: &[u8] = &[
    0x48, 0x8B, 0x07, // mov rax, qword ptr [rdi]
    0xC3,             // ret
];

// ---- __rt_sched_store: rdi = ptr, rax = val -> store qword -----------------
const STORE: &[u8] = &[
    0x48, 0x89, 0x07, // mov qword ptr [rdi], rax
    0xC3,             // ret
];
