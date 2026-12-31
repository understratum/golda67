//! Phase-6 (6a): deterministic multi-core primitives — hand-encoded x86-64
//! runtime helpers. No host compiler/runtime is invoked by generated programs;
//! these helpers are emitted into `.text` and use raw Linux syscalls.
//!
//! Design: **deterministic multi-core via processes, not threads.** We use
//! `fork(2)` to spawn independent worker processes (each gets its own private
//! copy of the address space and its own kernel-provided stack — no manual
//! stack setup, no shared-scheduler contention), a `mmap(2)` MAP_SHARED
//! anonymous region for partial results. Compiler-emitted parallel paths join
//! each recorded child with exact-PID `wait4`; the public any-child `sched.wait`
//! helper is permanent compatibility, not that join primitive. Because every
//! worker computes a *fixed, index-partitioned* chunk and the parent combines
//! partials in a *fixed order*, the result is identical regardless of how many
//! workers run or how the kernel schedules them. This preserves Golda's
//! determinism guarantee (see the E0303 parallel purity check) while gaining
//! real multi-core wall-clock scaling.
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

/// Maximum number of recorded children in one compiler-emitted parallel scope.
/// The PID table is private to the parent and has exactly this many qwords.
pub(crate) const PAR_MAX_WORKERS: usize = 64;
/// Byte stride of one shared parallel record. Worker `i` owns the payload at
/// `base + i * 16` and its validity qword at `base + i * 16 + 8`. Both paths
/// (`par_reduce` and `par_for`) use this same layout and publication protocol.
pub(crate) const PAR_RECORD_STRIDE: usize = 16;
pub(crate) const PAR_VALID_OFFSET: usize = 8;
/// The only accepted validity value. The parent explicitly zeroes both qwords
/// of every record before the first fork; a child stores the complete payload
/// first and then publishes this single aligned qword. A value other than zero
/// or this constant is not a successful publication.
pub(crate) const PAR_VALID_QWORD: u64 = 1;

/// Emits the raw x86-64 bytes for a Phase-6 runtime helper.
pub(crate) fn helper(name: &str) -> Vec<u8> {
    match name {
        "__rt_sched_mmap" => MMAP.to_vec(),
        "__rt_sched_fork" => FORK.to_vec(),
        "__rt_sched_wait" => WAIT.to_vec(),
        "__rt_sched_load" => LOAD.to_vec(),
        "__rt_sched_store" => STORE.to_vec(),
        "__rt_sched_workers" => sched_workers(),
        other => panic!("unknown par-thread helper {other}"),
    }
}

/// `__rt_sched_workers`: () -> rax = number of CPUs the calling process may
/// run on (the bit-count of the `sched_getaffinity(0, ...)` mask), >= 1.
///
/// `sched_getaffinity` (syscall 204) respects cgroup CPU affinity, so this is
/// the true "real usable core" count. Built with a tiny label resolver so the
/// rel8 jump offsets are always correct. The bit-count is a portable
/// `n &= n-1` loop (no `popcnt` dependency), so the helper runs on any
/// x86-64 kernel without a CPU-feature guard.
fn sched_workers() -> Vec<u8> {
    use std::collections::HashMap;
    let mut b: Vec<u8> = Vec::new();
    let mut labels: HashMap<&'static str, usize> = HashMap::new();
    let mut fwd: Vec<(usize, &'static str)> = Vec::new();
    macro_rules! emit {
        ($($x:expr),* $(,)?) => { b.extend_from_slice(&[$($x),*]); };
    }
    macro_rules! lab {
        ($n:expr) => { labels.insert($n, b.len()); };
    }
    macro_rules! jcc {
        ($op:expr, $n:expr) => { let p = b.len(); b.extend_from_slice(&[$op, 0u8]); fwd.push((p, $n)); };
    }
    macro_rules! jmp {
        ($op:expr, $n:expr) => { let p = b.len(); b.extend_from_slice(&[$op, 0u8]); fwd.push((p, $n)); };
    }

    emit![0x48, 0x81, 0xEC, 0x90, 0, 0, 0];  // sub rsp, 144 (128-byte mask + pad; imm32 — 144 > 127 so imm8 would sign-extend to -112)
    emit![0x48, 0x31, 0xFF];                  // xor rdi, rdi        (pid = 0 = self)
    emit![0x48, 0xC7, 0xC6, 0x80, 0, 0, 0];   // mov rsi, 128        (cpusetsize)
    emit![0x48, 0x89, 0xE2];                  // mov rdx, rsp        (mask buffer)
    emit![0xB8, 0xCC, 0, 0, 0];               // mov eax, 204        (sys_sched_getaffinity)
    emit![0x0F, 0x05];                        // syscall
    emit![0x48, 0x85, 0xC0];                  // test rax, rax
    jcc![0x78, "fallback"];                   // js fallback (errno)
    // rax = bytes written (<= cpusetsize = 128), no clamp needed.
    emit![0x4D, 0x31, 0xC9];                  // xor r9, r9          (total = 0)
    emit![0x48, 0x31, 0xF6];                  // xor rsi, rsi        (byte index = 0)
    lab!("count_loop");
    emit![0x48, 0x39, 0xC6];                  // cmp rsi, rax (byte index - bytes)
    jcc![0x7D, "done"];                       // jge done (byte index >= bytes)
    emit![0x48, 0x0F, 0xB6, 0x14, 0x34];     // movzx rdx, byte [rsp+rsi]
    // Clear only at the byte boundary; the backedge must preserve the count.
    emit![0x31, 0xC9];                         // xor ecx, ecx  (per-byte count)
    lab!("byte_loop");
    emit![0x48, 0x85, 0xD2];                  // test rdx, rdx
    jcc![0x74, "next_byte"];                  // jz next_byte
    emit![0x49, 0x89, 0xD0];                  // mov r8, rdx         (n)
    emit![0x49, 0x83, 0xE8, 0x01];            // sub r8, 1           (n-1)
    emit![0x4C, 0x21, 0xC2];                  // and rdx, r8         (n &= n-1)
    emit![0x48, 0xFF, 0xC1];                  // inc rcx             (count++)
    jmp![0xEB, "byte_loop"];
    lab!("next_byte");
    emit![0x49, 0x01, 0xC9];                  // add r9, rcx         (total += per-byte)
    emit![0x48, 0xFF, 0xC6];                  // inc rsi             (next byte)
    jmp![0xEB, "count_loop"];
    lab!("done");
    emit![0x4D, 0x85, 0xC9];                  // test r9, r9
    jcc![0x75, "ret"];                        // jnz ret
    emit![0x49, 0xC7, 0xC1, 0x01, 0, 0, 0];   // mov r9, 1           (>= 1)
    jmp![0xEB, "ret"];
    lab!("ret");
    emit![0x48, 0x81, 0xC4, 0x90, 0, 0, 0];  // add rsp, 144 (imm32, matching the sub above)
    emit![0x4C, 0x89, 0xC8];                  // mov rax, r9
    emit![0xC3];                              // ret
    lab!("fallback");
    emit![0x49, 0xC7, 0xC1, 0x01, 0, 0, 0];   // mov r9, 1 (ret reads r9)
    jmp![0xEB, "ret"];

    for (pos, label) in fwd {
        let target = *labels.get(label).expect("sched_workers: missing label");
        let end = pos + 2;
        let off = target as i32 - end as i32;
        b[pos + 1] = off as u8;
    }
    b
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
// Permanent compatibility remainder: public StdFn::SchedWait still uses this
// any-child helper and its lowering is intentionally retained. Compiler-emitted
// par_reduce/par_for do not call it; they use __rt_scope_wait_exact with the
// exact PID recorded before each fork.
// wait4(-1, NULL, 0, NULL): reap any child. The raw syscall is wait4 (61);
// `waitpid` is a libc wrapper over it. Syscall ABI args: rdi=pid, rsi=status,
// rdx=options, r10=rusage (rcx is clobbered by `syscall`). This public
// compatibility helper deliberately does not identify or join a particular
// worker; compiler-emitted parallel scopes use the exact-PID scope helper.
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
