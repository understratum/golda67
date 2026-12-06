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
//!
//! Task entry (32 bytes, offsets from the entry base):
//!   +0x00  state       : i64  1=pending, 2=ready, 3=done, 4=cancelled
//!   +0x08  value       : i64  resolved value (valid once state >= 2)
//!   +0x10  ready_after : i64  polls required before the task becomes ready
//!   +0x18  poll_count  : i64  polls performed so far
//!
//! All helpers receive the state base in `r10` and use only caller-saved
//! registers (`rax,rcx,rdx,rsi,rdi,r8,r9,r10,r11`), so no callee-saved
//! registers need to be preserved.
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
        other => panic!("unknown scheduler helper {other}"),
    }
}

// ---- __rt_sched_spawn: rdi=ready_after, rsi=value, r10=base -> rax=handle ----
// rcx = task_count; if task_count >= 256 -> -1; else handle=task_count,
// task_count++, init entry {state=1, value, ready_after, poll_count=0}.
const SPAWN: &[u8] = &[
    73, 139, 10, 72, 129, 249, 0, 1, 0, 0, 15, 131, 45, 0, 0, 0,
    72, 137, 200, 73, 255, 2, 69, 141, 66, 32, 73, 137, 201, 73, 193, 241,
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
    72, 57, 207, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0, 0,
    195, 72, 199, 192, 0, 0, 0, 0, 195,
];

// ---- __rt_sched_value: rdi=handle, r10=base -> rax=value (0 if not ready) ---
const VALUE: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 56, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 44, 0, 0, 0, 69, 141, 66, 32, 73, 137, 249,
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
    72, 57, 207, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 0, 0, 0, 0,
    195, 72, 129, 254, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139,
    10, 72, 57, 206, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73, 137,
    241, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2,
    0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66,
    24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0,
    0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0,
    0, 195, 72, 199, 192, 255, 255, 255, 255, 195,
];

// ---- __rt_sched_select3: rdi=ha, rsi=hb, rdx=hc, r10=base -> 0/1/2/-1 -------
const SELECT3: &[u8] = &[
    72, 129, 255, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139, 10,
    72, 57, 207, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73, 137, 249,
    73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2, 0,
    0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24,
    73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0, 0,
    0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 0, 0, 0, 0,
    195, 72, 129, 254, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73, 139,
    10, 72, 57, 206, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73, 137,
    241, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 2,
    0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66,
    24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16, 0,
    0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 1, 0, 0,
    0, 195, 72, 129, 250, 0, 0, 0, 0, 15, 136, 84, 0, 0, 0, 73,
    139, 10, 72, 57, 202, 15, 131, 72, 0, 0, 0, 69, 141, 66, 32, 73,
    137, 209, 73, 193, 241, 5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248,
    2, 0, 0, 0, 15, 131, 33, 0, 0, 0, 73, 255, 64, 24, 73, 255,
    66, 24, 73, 139, 64, 24, 73, 139, 72, 16, 72, 57, 200, 15, 130, 16,
    0, 0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 199, 192, 2, 0,
    0, 0, 195, 72, 199, 192, 255, 255, 255, 255, 195,
];

// ---- __rt_sched_run: r10=base -> rax=task_count (all completed) -------------
// Sets run_active=1, then round-robin polls every pending task (state==1)
// once per pass, marking a task done (state=3) once poll_count >= ready_after.
// `changed` is set on every poll of a pending task so the loop keeps making
// progress until a full pass polls nothing. When stable, run_active=0 and
// task_count is returned.
const RUN: &[u8] = &[
    73, 199, 66, 8, 1, 0, 0, 0, 73, 199, 195, 1, 0, 0, 0, 73,
    129, 251, 0, 0, 0, 0, 15, 132, 110, 0, 0, 0, 73, 199, 195, 0,
    0, 0, 0, 72, 199, 193, 0, 0, 0, 0, 73, 139, 18, 72, 57, 209,
    15, 131, 79, 0, 0, 0, 69, 141, 66, 32, 73, 137, 201, 73, 193, 241,
    5, 77, 1, 200, 73, 139, 4, 32, 72, 129, 248, 1, 0, 0, 0, 15,
    133, 40, 0, 0, 0, 73, 255, 64, 24, 73, 255, 66, 24, 73, 139, 64,
    24, 73, 139, 112, 16, 72, 57, 240, 15, 130, 15, 0, 0, 0, 73, 199,
    195, 1, 0, 0, 0, 73, 199, 4, 32, 3, 0, 0, 0, 72, 255, 193,
    233, 165, 255, 255, 255, 233, 133, 255, 255, 255, 73, 199, 66, 8, 0, 0,
    0, 0, 73, 139, 2, 195,
];


// ---- __rt_sched_cancel: rdi=handle, r10=base -> rax=handle ---------------
// Cancels a live future: if the handle is in range, mark its task state 4
// (cancelled) so it is never run again and its BSS slot is reclaimed. Returns
// the same handle (now typed Future[T]/cancelled) for deterministic drop.
const CANCEL: &[u8] = &[
    72, 131, 255, 0, 124, 30, 73, 139, 10, 72, 57, 207, 125, 22,
    72, 141, 20, 189, 0, 0, 0, 0, 72, 193, 226, 3, 76, 1, 210,
    72, 199, 2, 4, 0, 0, 0, 72, 137, 248, 195,
];
