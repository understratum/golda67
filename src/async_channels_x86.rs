//! Phase-3 phase-typed channels: hand-encoded x86-64 runtime helpers for
//! linear `Chan[T]` handles with an `Open`/`Closed` phase. Like the scheduler,
//! these helpers operate on a demand-paged BSS channel table whose base address
//! is passed in `r10` by the caller (the codegen computes it via a `BssOff`
//! relocation, so the helpers stay position-independent).
//!
//! Channel state table layout (offsets from the base pointer in `r10`):
//!   +0x00  chan_count : i64  number of channels created
//!   +0x08  channel table : [ { has_value, value, closed }; 256 ]
//!
//! Channel entry (24 bytes, offsets from the entry base):
//!   +0x00  has_value : i64  1 if a value is buffered
//!   +0x08  value     : i64  buffered value
//!   +0x10  closed    : i64  1 once the channel is closed
//!
//! A channel is a single-slot rendezvous: `send` buffers a value when empty
//! (returns 1) and refuses when full (returns 0); `receive` takes the buffered
//! value (returns it) when present and returns 0 when empty. The phase system
//! (Open/Closed) is enforced by the frontend; the runtime checks `closed`
//! defensively so a misuse can never corrupt the table.
//!
//! All helpers receive the state base in `r10` and use only caller-saved
//! registers, so no callee-saved registers need to be preserved. Every byte
//! sequence below was generated with the system assembler and cross-checked
//! with `objdump -D -b binary -m i386:x86-64`.

/// Emits the raw x86-64 bytes for a channel runtime helper.
pub(crate) fn helper(name: &str) -> Vec<u8> {
    match name {
        "__rt_chan_create" => CREATE.to_vec(),
        "__rt_chan_send" => SEND.to_vec(),
        "__rt_chan_receive" => RECEIVE.to_vec(),
        "__rt_chan_close" => CLOSE.to_vec(),
        other => panic!("unknown channel helper {other}"),
    }
}

// ---- __rt_chan_create: r10=base -> rax=handle ---------------------------
// rcx = chan_count; if chan_count >= 256 -> -1; else handle=chan_count,
// chan_count++, init entry {has_value=0, value=0, closed=0}. The entry table
// starts at +0x08 (after chan_count), so each entry base is `r10 + 8 + h*24`.
const CREATE: &[u8] = &[
    73, 139, 10, 72, 129, 249, 0, 1, 0, 0, 125, 45, 72, 137, 200, 72,
    131, 193, 1, 73, 137, 10, 72, 107, 208, 24, 76, 1, 210, 72, 131,
    194, 8, 72, 199, 2, 0, 0, 0, 0, 72, 199, 66, 8, 0, 0, 0, 0, 72,
    199, 66, 16, 0, 0, 0, 0, 195, 72, 199, 192, 255, 255, 255, 255, 195,
];

// ---- __rt_chan_send: rdi=handle, rsi=value, r10=base -> rax=0/1 ----------
// Out-of-range or closed handle -> 0; full (has_value) -> 0; else buffer the
// value, set has_value=1, return 1.
const SEND: &[u8] = &[
    72, 131, 255, 0, 124, 51, 73, 139, 10, 72, 57, 207, 125, 43, 72,
    107, 215, 24, 76, 1, 210, 72, 131, 194, 8, 72, 131, 122, 16, 0,
    117, 25, 72, 131, 58, 0, 117, 19, 72, 137, 114, 8, 72, 199, 2,
    1, 0, 0, 0, 72, 199, 192, 1, 0, 0, 0, 195, 72, 49, 192, 195,
];

// ---- __rt_chan_receive: rdi=handle, r10=base -> rax=value ---------------
// Out-of-range or closed handle -> 0; empty -> 0; else take the value, clear
// has_value, and return the value.
const RECEIVE: &[u8] = &[
    72, 131, 255, 0, 124, 44, 73, 139, 10, 72, 57, 207, 125, 36, 72,
    107, 215, 24, 76, 1, 210, 72, 131, 194, 8, 72, 131, 122, 16, 0,
    117, 18, 72, 131, 58, 0, 116, 12, 72, 139, 66, 8, 72, 199, 2,
    0, 0, 0, 0, 195, 72, 49, 192, 195,
];

// ---- __rt_chan_close: rdi=handle, r10=base -> rax=handle ----------------
// In-range handle: mark the entry closed (closed=1) and return the handle.
const CLOSE: &[u8] = &[
    72, 131, 255, 0, 124, 27, 73, 139, 10, 72, 57, 207, 125, 19, 72,
    107, 215, 24, 76, 1, 210, 72, 131, 194, 8, 72, 199, 66, 16, 1,
    0, 0, 0, 72, 137, 248, 195,
];
