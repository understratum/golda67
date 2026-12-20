//! Phase-2 deterministic cooperative scheduler: hand-encoded x86-64 runtime
//! helpers. No host compiler/runtime is invoked by generated programs; these
//! helpers are emitted into `.text` and operate on a demand-paged BSS state
//! block whose base address is passed in `r10` by the caller (the codegen
//! computes it via a `BssOff` relocation, so the helpers stay position-
//! independent and never hardcode an absolute address).
//!
//! Scheduler state layout (offsets from the base pointer in `r10`):
//!   +0x00  task_count   : i64  number of spawned tasks
//!   +0x08  run_active   : i64  1 while `run()` is executing
//!   +0x10  yield_count  : i64  cooperative yields observed during `run()`
//!   +0x18  total_polls  : i64  cumulative polls across all tasks
//!   +0x20  task table   : [ { state, value, ready_after, poll_count }; 256 ]
//!   +0x2020 io pollfd    : [ { fd, events, revents }; 256 ]  (Phase-4 I/O driver)
//!   +0x4020 io handle    : [ handle ; 256 ]  (task handle per pollfd slot)
//!
//! Task entry (32 bytes, offsets from the entry base):
//!   +0x00  state       : i64  1=pending, 2=ready, 3=done, 4=cancelled
//!   +0x08  value       : i64  resolved value (valid once state >= 2)
//!   +0x10  ready_after : i64  polls required before the task becomes ready.
//!                     Phase-4 sentinels: -1 = I/O-bound (fd in `value`),
//!                     -2 = IRQ-bound (cap address in `value`). These tasks are
//!                     never resolved by poll-count; `__rt_sched_io_poll` drives
//!                     them to readiness via the OS.
//!   +0x18  poll_count  : i64  polls performed so far
//!
//! All helpers receive the state base in `r10`. The Linux I/O poll driver
//! uses r12–r15 and saves/restores them in its wrapper; the small scalar
//! helpers use caller-saved registers.
//!
//! Every byte sequence below was generated with a verified x86-64 encoder and
//! cross-checked with `objdump -D -b binary -m i386:x86-64` so the register
//! encodings (notably the REX.B bit for `r8`-`r11` bases and the `/r` opcode
//! extensions) are correct.

/// Emits the raw x86-64 bytes for a scheduler runtime helper.
pub(crate) fn helper(name: &str) -> Vec<u8> {
    match name {
        "__rt_sched_spawn" => SPAWN.to_vec(),
        "__rt_sched_poll" => POLL.to_vec(),
        "__rt_sched_value" => VALUE.to_vec(),
        "__rt_sched_yield" => YIELD.to_vec(),
        "__rt_sched_select2" => SELECT2.to_vec(),
        "__rt_sched_select3" => SELECT3.to_vec(),
        "__rt_sched_run" => RUN.to_vec(),
        "__rt_sched_cancel" => CANCEL.to_vec(),
        "__rt_sched_io_poll" => preserve_poll_registers(IO_POLL),
        other => panic!("unknown scheduler helper {other}"),
    }
}

// Both drivers use r12-r15 as scratch. Golda can keep live values in
// these callee-saved registers. Branches target the final result instruction,
// never the ret itself, so the appended epilogue is reached on every path.
fn preserve_poll_registers(body: &[u8]) -> Vec<u8> {
    assert_eq!(body.last(), Some(&0xc3));
    let mut code = vec![0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57];
    code.extend_from_slice(&body[..body.len()-1]);
    code.extend_from_slice(&[0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0xc3]);
    code
}

/// Bare-metal x86-64 `__rt_sched_io_poll` driver. Same ABI as the OS drivers
/// (`rdi=timeout_ms, r10=base -> rax=ready_count`) and identical task-table
/// layout / I/O+IRQ sentinels, but there is no OS kernel on bare metal, so the
/// Linux `ppoll(271)` syscall is replaced by a **non-blocking, syscall-free**
/// scan:
///   - IRQ-bound tasks (`ready_after == -2`, cap address in `value`) are marked
///     ready when their controller pending register (`cap+8`) is non-zero —
///     pure memory, identical to the OS paths.
///   - I/O-bound tasks (`ready_after == -1`, fd in `value`) are driven by a
///     polled memory-mapped device: the fd is an MMIO status-register address,
///     and the task is marked ready when the qword at `[fd]` is non-zero
///     (the standard bare-metal polled-I/O readiness model).
///   - `timeout_ms` is accepted for ABI compatibility but not used to block
///     (no OS scheduler to sleep); the driver polls once and returns, so it is
///     deterministic and cannot hang. The caller can loop to busy-wait.
/// No `syscall` instruction is emitted.
pub(crate) fn baremetal_io_poll() -> Vec<u8> {
    preserve_poll_registers(IO_POLL_BAREMETAL)
}

const IO_POLL_BAREMETAL: &[u8] = &[
    0x4d, 0x89, 0xd4, 0x4d, 0x31, 0xdb, 0x49, 0x8b, 0x0c, 0x24, 0x48, 0x31,
    0xd2, 0x48, 0x39, 0xca, 0x7d, 0x76, 0x49, 0x8d, 0x44, 0x24, 0x20, 0x49,
    0x89, 0xd0, 0x49, 0xc1, 0xe0, 0x05, 0x4c, 0x01, 0xc0, 0x4c, 0x8b, 0x00,
    0x49, 0x83, 0xf8, 0x01, 0x75, 0x59, 0x4c, 0x8b, 0x40, 0x10, 0x49, 0x83,
    0xf8, 0xff, 0x74, 0x2c, 0x49, 0x83, 0xf8, 0xfe, 0x75, 0x49, 0x4c, 0x8b,
    0x40, 0x08, 0x4d, 0x85, 0xc0, 0x74, 0x40, 0x4d, 0x8b, 0x48, 0x08, 0x4d,
    0x85, 0xc9, 0x74, 0x37, 0x48, 0xc7, 0x00, 0x03, 0x00, 0x00, 0x00, 0x48,
    0xc7, 0x40, 0x08, 0x01, 0x00, 0x00, 0x00, 0x49, 0xff, 0xc3, 0xeb, 0x23,
    0x4c, 0x8b, 0x40, 0x08, 0x4d, 0x85, 0xc0, 0x74, 0x1a, 0x4d, 0x8b, 0x08,
    0x4d, 0x85, 0xc9, 0x74, 0x12, 0x48, 0xc7, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x48, 0xc7, 0x40, 0x08, 0x01, 0x00, 0x00, 0x00, 0x49, 0xff, 0xc3, 0x48,
    0xff, 0xc2, 0xeb, 0x85, 0x4c, 0x89, 0xd8, 0xc3,
];

// ---- __rt_sched_spawn: rdi=ready_after, rsi=value, r10=base -> rax=handle ----
// rcx = task_count; if task_count >= 256 -> -1; else handle=task_count,
// task_count++, init entry {state=1, value, ready_after, poll_count=0}.
const SPAWN: &[u8] = &[
    73, 139, 10, 72, 129, 249, 0, 1, 0, 0, 15, 131, 45, 0, 0, 0,
    72, 137, 200, 73, 255, 2, 77, 141, 66, 32, 73, 137, 201, 73, 193, 241,
    5, 77, 1, 200, 73, 137, 112, 8, 73, 137, 120, 16, 73, 199, 4, 32,
    1, 0, 0, 0, 73, 199, 64, 24, 0, 0, 0, 0, 195, 72, 199, 192,
    255, 255, 255, 255, 195,
];

// ---- __rt_sched_poll: rdi=handle, r10=base -> rax=0/1 -----------------------
// Negative handle -> 0; handle >= task_count -> 0. If state >= 2 -> 1.
// Else poll_count++, total_polls++; if poll_count >= ready_after set state=3
// (done) and return 1, else return 0.
const POLL: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0, 0,
    195, 72, 199, 192, 0, 0, 0, 0, 195,
];

// ---- __rt_sched_value: rdi=handle, r10=base -> rax=value (0 if not ready) ---
const VALUE: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 56, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 44, 0, 0, 0, 77, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 8, 0, 0, 0, 72, 199, 192, 0, 0, 0, 0, 195,
    73, 139, 64, 8, 195, 72, 199, 192, 0, 0, 0, 0, 195,
];

// ---- __rt_sched_yield: r10=base -> rax=1 if run_active else 0 --------------
const YIELD: &[u8] = &[
    73, 139, 66, 8, 72, 129, 248, 0, 0, 0, 0, 15, 132, 12, 0, 0,
    0, 73, 255, 66, 16, 72, 199, 192, 1, 0, 0, 0, 195, 72, 199, 192,
    0, 0, 0, 0, 195,
];

// ---- __rt_sched_select2: rdi=ha, rsi=hb, r10=base -> rax=0/1/-1 ------------
// Poll a first (returns 0 if ready), else poll b (returns 1 if ready),
// else -1. Each poll follows the same pending->done transition as `poll`.
const SELECT2: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 0, 0, 0, 0,
    195, 72, 129, 254, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139,
    10, 72, 57, 206, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73, 137,
    241, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2,
    0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66,
    24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0,
    0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0,
    0, 195, 72, 199, 192, 255, 255, 255, 255, 195,
];

// ---- __rt_sched_select3: rdi=ha, rsi=hb, rdx=hc, r10=base -> 0/1/2/-1 -------
const SELECT3: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 0, 0, 0, 0,
    195, 72, 129, 254, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139,
    10, 72, 57, 206, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73, 137,
    241, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2,
    0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66,
    24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0,
    0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0,
    0, 195, 72, 129, 250, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73,
    139, 10, 72, 57, 202, 15, 131, 72, 0, 0, 0, 77, 141, 66, 32, 73,
    137, 209, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248,
    2, 0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255,
    66, 24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16,
    0, 0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 2, 0,
    0, 0, 195, 72, 199, 192, 255, 255, 255, 255, 195,
];

// ---- __rt_sched_run: r10=base -> rax=task_count (all completed) -------------
// Sets run_active=1, then round-robin polls every pending task (state==1)
// once per pass, marking a compute task done (state=3) once poll_count >= ready_after.
// I/O and IRQ sentinels remain pending for io_poll and are not spun on.
// `changed` is set on every poll of a pending task so the loop keeps making
// progress until a full pass polls nothing. When stable, run_active=0 and
// task_count is returned.
const RUN: &[u8] = &[
    73, 199, 66, 8, 1, 0, 0, 0, 69, 49, 219, 49, 201, 73, 59, 10,
    115, 63, 77, 141, 66, 32, 73, 137, 201, 73, 193, 225, 5, 77, 1, 200,
    73, 131, 56, 1, 117, 38, 73, 131, 120, 16, 0, 124, 31, 65, 187, 1,
    0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24, 73, 139, 64, 24, 73,
    59, 64, 16, 114, 7, 73, 199, 0, 3, 0, 0, 0, 72, 255, 193, 235,
    188, 77, 133, 219, 117, 178, 73, 199, 66, 8, 0, 0, 0, 0, 73, 139,
    2, 195,
];


// ---- __rt_sched_cancel: rdi=handle, r10=base -> rax=handle ---------------
// Cancels a live future: if the handle is in range, mark its task state 4
// (cancelled) so it is never run again and its BSS slot is reclaimed. Returns
// the same handle (now typed Future[T]/cancelled) for deterministic drop.
const CANCEL: &[u8] = &[
    72, 131, 255, 0, 124, 31, 73, 139, 10, 72, 57, 207, 125, 23,
    72, 141, 20, 189, 0, 0, 0, 0, 72, 193, 226, 3, 76, 1, 210,
    72, 199, 66, 32, 4, 0, 0, 0, 72, 137, 248, 195,
];

// ---- __rt_sched_io_poll: rdi=timeout(ms), r10=base -> rax=ready count -------
// Phase-4 real async I/O driver. Scans the task table for I/O-bound tasks
// (ready_after == -1, fd in `value`) and IRQ-bound tasks (ready_after == -2,
// cap address in `value`). IRQ-bound tasks whose controller pending register
// (cap+8) is non-zero are marked done immediately. I/O-bound fds are collected
// into a pollfd array (BSS +0x2020) with a parallel task-handle array
// (BSS +0x4020), then a single `ppoll(2)` syscall determines readiness; each
// ready fd marks its task done (state=3, value=1). Returns the total number of
// tasks driven to readiness (io + irq).
//
// Uses `ppoll(271)` rather than `poll(2)`: the golda runtime emits raw
// `syscall` instructions, and in sandboxed/container environments the raw
// `poll(73)` syscall is rejected (EBADF) while `ppoll(271)` is allowed. ppoll
// takes the same pollfd array plus a `struct timespec *` timeout and a sigmask
// pointer (passed as 0/NULL). The millisecond timeout in `rdi` is converted to
// a timespec {tv_sec, tv_nsec} at BSS +0x4828.
//
// NOTE on the kernel `struct pollfd` layout: it is 8 bytes
// (`int fd; short events; short revents;`), so the pollfd stride is 8, `events`
// lives at offset 4 and `revents` at offset 6 (read back with `movzwq 0x6`).
// The `ppoll(2)` syscall clobbers `r11` (and `rcx`), so the running ready-count
// is saved to a scratch slot at BSS +0x4820 across the syscall and restored
// afterwards. `r10` (the state base) must be 0 for the ppoll sigmask argument,
// so it is saved/restored with `push`/`pop` around the syscall. The scratch
// slots (+0x4820 count, +0x4828/+0x4830 timespec) sit just past the io_handle
// table (which ends at +0x4820) and well inside the 0x5020 scheduler block.
const IO_POLL: &[u8] = &[
    73, 137, 252, 77, 49, 219, 77, 49, 237, 77, 141, 178, 32, 32, 0, 0,
    77, 141, 186, 32, 64, 0, 0, 73, 139, 10, 72, 49, 210, 72, 57, 202,
    125, 125, 73, 141, 66, 32, 73, 137, 208, 73, 193, 224, 5, 76, 1, 192,
    76, 139, 0, 73, 131, 248, 1, 117, 52, 76, 139, 64, 16, 73, 131, 248,
    255, 116, 47, 73, 131, 248, 254, 117, 36, 76, 139, 64, 8, 77, 133, 192,
    116, 27, 77, 139, 72, 8, 77, 133, 201, 116, 18, 72, 199, 0, 3, 0,
    0, 0, 72, 199, 64, 8, 1, 0, 0, 0, 73, 255, 195, 72, 255, 194,
    235, 171, 76, 139, 64, 8, 77, 137, 233, 73, 193, 225, 3, 77, 1, 241,
    77, 137, 1, 102, 65, 199, 65, 4, 1, 0, 73, 137, 208, 77, 137, 233,
    73, 193, 225, 3, 77, 1, 249, 77, 137, 1, 73, 255, 197, 235, 206, 77,
    133, 237, 15, 132, 175, 0, 0, 0, 77, 137, 154, 32, 72, 0, 0, 76,
    137, 224, 72, 153, 72, 199, 193, 232, 3, 0, 0, 72, 247, 249, 73, 137,
    130, 40, 72, 0, 0, 72, 137, 208, 72, 199, 193, 64, 66, 15, 0, 72,
    247, 233, 73, 137, 130, 48, 72, 0, 0, 76, 137, 247, 76, 137, 238, 73,
    141, 146, 40, 72, 0, 0, 65, 82, 77, 49, 210, 72, 199, 192, 15, 1,
    0, 0, 15, 5, 65, 90, 72, 133, 192, 126, 85, 77, 139, 154, 32, 72,
    0, 0, 72, 49, 210, 76, 57, 234, 125, 77, 73, 137, 208, 73, 193, 224,
    3, 77, 1, 240, 77, 15, 183, 72, 6, 77, 133, 201, 116, 45, 73, 137,
    209, 73, 193, 225, 3, 77, 1, 249, 77, 139, 1, 73, 141, 66, 32, 77,
    137, 193, 73, 193, 225, 5, 76, 1, 200, 72, 199, 0, 3, 0, 0, 0,
    72, 199, 64, 8, 1, 0, 0, 0, 73, 255, 195, 72, 255, 194, 235, 181,
    77, 139, 154, 32, 72, 0, 0, 76, 137, 216, 195,
];
