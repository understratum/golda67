//! Temporary B0 Linux host primitives. No host compiler/runtime is invoked by
//! generated programs. Port these encodings/contracts to runtime/host/linux.gld
//! at R7; this is NOT the final cross-platform R1 host layer.
use std::collections::HashMap;

#[derive(Default)]
struct Code { bytes:Vec<u8>, labels:HashMap<&'static str,usize>, patches:Vec<(usize,&'static str)> }
impl Code {
    fn b(&mut self,b:&[u8]) {self.bytes.extend_from_slice(b);}
    fn label(&mut self,s:&'static str) {assert!(self.labels.insert(s,self.bytes.len()).is_none());}
    fn branch(&mut self,op:&[u8],target:&'static str) {self.b(op);self.patches.push((self.bytes.len(),target));self.b(&[0;4]);}
    fn end(mut self)->Vec<u8> {
        for (offset,label) in self.patches {let disp=i32::try_from(self.labels[label] as i64-offset as i64-4).expect("host helper branch extent");self.bytes[offset..offset+4].copy_from_slice(&disp.to_le_bytes());}self.bytes
    }
}

pub(crate) fn helper(name:&str)->Vec<u8> {
    let mut c=Code::default();
    match name {
        // Internal building block for a future scoped process owner. This is
        // deliberately not mapped to a source intrinsic or used as a proof of
        // lifecycle by the existing scheduler.
        "__rt_scope_wait_exact"=>{
            // rdi = exact positive child PID. Return wait status on success,
            // -errno on failure; retry only EINTR. Never wait for an arbitrary
            // child. A traced-child stop is not terminal: the caller must
            // inspect status and track each successful fork separately.
            c.b(&[0x48,0x83,0xff,1]); // cmp rdi, 1
            c.branch(&[0x0f,0x8c],"invalid"); // jl
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]); // cmp rdi, INT_MAX
            c.branch(&[0x0f,0x8f],"invalid"); // jg
            c.b(&[0x48,0x83,0xec,8]); // private wait status on stack
            c.label("wait");
            // A successful exact wait must publish status. A sentinel whose
            // low seven bits encode a stop prevents an untouched output from
            // being mistaken for a terminal child by downstream logic.
            c.b(&[0xc7,0x04,0x24,0x7f,0,0,0]); // status = nonterminal sentinel
            c.b(&[0x48,0x89,0xe6,0x31,0xd2,0x45,0x31,0xd2]); // rsi=rsp; options=0; rusage=NULL
            c.b(&[0xb8,61,0,0,0,0x0f,0x05]); // wait4(pid, &status, 0, NULL)
            c.b(&[0x48,0x83,0xf8,0xfc]); // cmp rax, -EINTR
            c.branch(&[0x0f,0x84],"wait");
            c.b(&[0x48,0x85,0xc0]); // test rax,rax
            c.branch(&[0x0f,0x88],"finish");
            // Only the exact positive PID is accepted as a successful join.
            c.b(&[0x48,0x39,0xf8]); // cmp rax,rdi
            c.branch(&[0x0f,0x85],"unexpected");
            c.b(&[0x83,0x3c,0x24,0x7f]);c.branch(&[0x0f,0x84],"unexpected"); // status untouched
            c.b(&[0x8b,0x04,0x24]); // mov eax, dword [rsp]
            c.branch(&[0xe9],"finish");
            c.label("unexpected");
            c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]); // -EIO
            c.label("finish");
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_scope_clone_pidfd_registered"=>{
            // Experimental internal primitive, NOT a source intrinsic and NOT
            // used by the existing scope. rdi points to an exclusive private
            // empty qword PID slot, rsi to a disjoint private qword initialized
            // to -1 for a pidfd. clone(CLONE_PIDFD|SIGCHLD, NULL, &fd, NULL,
            // NULL) obtains identity atomically with child creation; unlike a
            // later pidfd_open(pid), there is no reaping/reuse window between
            // creating the child and acquiring its handle. This assumes the
            // caller owns both slots and prevents unrelated closes/reuse.
            // On success parent records PID first and also preserves any
            // nonnegative fd before validating the PID; child returns zero
            // without writing its private copy of the slots. An impossible
            // PID or unwritten/invalid fd returns -EIO but keeps every known
            // resource recorded: it is unresolved and MUST NOT be forgotten.
            // Errors leave the slots untouched. No retry/fallback after error.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x40,0xf6,0xc6,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x39,0xf7]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x83,0x3f,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0x3e,0xff]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xec,24]);
            c.b(&[0x48,0x89,0x3c,0x24,0x48,0x89,0x74,0x24,8]); // save slots
            c.b(&[0xc7,0x44,0x24,16,0xff,0xff,0xff,0xff]); // fd sentinel
            c.b(&[0xbf,0x11,0x10,0,0,0x31,0xf6,0x48,0x8d,0x54,0x24,16]);
            c.b(&[0x45,0x31,0xd2,0x45,0x31,0xc0,0xb8,56,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x8e],"done");
            c.b(&[0x48,0x8b,0x14,0x24,0x48,0x89,0x02]); // record PID first
            c.b(&[0x8b,0x54,0x24,16,0x85,0xd2]);c.branch(&[0x0f,0x88],"unresolved");
            c.b(&[0x48,0x8b,0x4c,0x24,8,0x48,0x89,0x11]); // preserve any nonnegative fd
            c.b(&[0x48,0x3d,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"unresolved"); // impossible wide PID
            c.branch(&[0xe9],"done");
            c.label("unresolved");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,24,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_scope_wait_pidfd_exact"=>{
            // Internal experiment: rdi=owned live pidfd, rsi=registered PID.
            // waitid(P_PIDFD,fd,&private_siginfo,WEXITED,NULL) binds waiting to
            // a kernel object rather than a recyclable integer. The caller
            // must prove this fd is the clone-time fd for this child, remains
            // open and exclusive throughout the call, and prevents SIGCHLD
            // auto-reaping. waitid ECHILD from a competing reaper is failure,
            // never a successful join. We do not close or consume the fd here.
            // Zero means exact normal exit status 0; -EIO means an abnormal,
            // incomplete or malformed result and MUST be treated as unknown
            // lifecycle by callers. Other errors are returned unchanged.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x8f],"invalid");
            c.b(&[0x53,0x41,0x54,0x48,0x81,0xec,0x88,0,0,0]);
            c.b(&[0x48,0x89,0xfb,0x49,0x89,0xf4]); // fd, expected pid
            c.label("retry");
            // All inspected fields begin invalid on every attempt, including
            // EINTR: untouched or partial synthetic success cannot join.
            c.b(&[0xc7,0x04,0x24,0,0,0,0,0xc7,0x44,0x24,8,0,0,0,0]);
            c.b(&[0xc7,0x44,0x24,16,0,0,0,0,0xc7,0x44,0x24,24,0xff,0xff,0xff,0xff]);
            c.b(&[0xbf,3,0,0,0,0x48,0x89,0xde,0x48,0x89,0xe2]);
            c.b(&[0x41,0xba,4,0,0,0,0x45,0x31,0xc0,0xb8,247,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.branch(&[0x0f,0x85],"bad"); // waitid success is exactly zero
            c.b(&[0x83,0x3c,0x24,17]);c.branch(&[0x0f,0x85],"bad"); // si_signo
            c.b(&[0x83,0x7c,0x24,8,1]);c.branch(&[0x0f,0x85],"bad"); // CLD_EXITED
            c.b(&[0x44,0x39,0x64,0x24,16]);c.branch(&[0x0f,0x85],"bad"); // exact si_pid
            c.b(&[0x83,0x7c,0x24,24,0]);c.branch(&[0x0f,0x85],"bad"); // status 0
            c.b(&[0x31,0xc0]);c.branch(&[0xe9],"done");
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x81,0xc4,0x88,0,0,0,0x41,0x5c,0x5b,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_scope_wait_pidfd_all"=>{
            // Experimental only, not connected to a scope or a source API.
            // rdi is an exclusive private array of <=64 pairs (PID, pidfd),
            // rsi is the number of pairs. PID zero denotes no pending wait;
            // its descriptor, including fd 0, is still owned by the caller.
            // Every nonzero pair must be the uniquely owned clone-time handle
            // for that exact child. Pairs must not alias, duplicate a child or
            // descriptor, or be concurrently changed. This routine neither
            // proves those preconditions nor closes any descriptors.
            // Clear only exact zero-status joins; retain *both* fields on any
            // failure because waitid may have consumed an abnormal/mismatched
            // event. Continue through later pairs and report the first error.
            // An error/retained pair is unknown, not a retry or cleanup permit.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x48,0x83,0xec,8]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x31,0xdb,0x45,0x31,0xf6]);
            c.label("next");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"done");
            c.b(&[0x49,0x8b,0x34,0x24,0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"advance");
            c.b(&[0x49,0x8b,0x7c,0x24,8]); // pidfd, PID
            c.branch(&[0xe8],"wait_one");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"error");
            c.b(&[0x49,0xc7,0x04,0x24,0,0,0,0]); // joined, fd still owned
            c.branch(&[0xe9],"advance");
            c.label("error");c.b(&[0x4d,0x85,0xf6]);c.branch(&[0x0f,0x85],"advance");
            c.b(&[0x49,0x89,0xc6]);
            c.label("advance");c.b(&[0x49,0x83,0xc4,16,0x48,0xff,0xc3]);c.branch(&[0xe9],"next");
            c.label("done");c.b(&[0x4c,0x89,0xf0,0x48,0x83,0xc4,8,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("empty");c.b(&[0x31,0xc0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("wait_one");c.b(&helper("__rt_scope_wait_pidfd_exact"));
        }
        "__rt_scope_close_pidfds"=>{
            // Internal descriptor cleanup for the pidfd composition: rdi is an
            // exclusive private array of <=64 (PID, fd) pairs, rsi the count.
            // Contract: only reached after every join succeeded, so every PID
            // slot is zero; fd slots are -1 (closed/never open) or owned
            // clone-time descriptors in 0..INT_MAX. The whole table is
            // validated before anything is closed, so a forged record never
            // causes a partial cleanup or closes an out-of-range number.
            // Each open descriptor is closed exactly once and its slot reset
            // to -1 only when close reports exactly zero; on any close error
            // the slot is retained (Linux may already have released the
            // descriptor, so retrying could close an unrelated reused number)
            // and the first error is returned. This helper cannot prove the
            // descriptors were never closed or replaced by unrelated code.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x31,0xdb,0x45,0x31,0xf6]);
            c.label("validate");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"close_pass");
            c.b(&[0x49,0x8d,0x04,0xdc,0x48,0x8d,0x04,0xd8]); // rax = pair base
            c.b(&[0x48,0x83,0x38,0]);c.branch(&[0x0f,0x85],"invalid_saved"); // PID must be zero
            c.b(&[0x48,0x8b,0x50,8]); // rdx = fd slot
            c.b(&[0x48,0x83,0xfa,0xff]);c.branch(&[0x0f,0x84],"validated");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid_saved");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid_saved");
            c.label("validated");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"validate");
            c.label("close_pass");
            c.b(&[0x31,0xdb]);
            c.label("close_loop");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"done");
            c.b(&[0x49,0x8d,0x04,0xdc,0x48,0x8d,0x04,0xd8]);
            c.b(&[0x48,0x8b,0x78,8]); // rdi = fd
            c.b(&[0x48,0x83,0xff,0xff]);c.branch(&[0x0f,0x84],"close_next");
            c.b(&[0xb8,3,0,0,0,0x0f,0x05]); // close
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"close_error");
            c.b(&[0x49,0x8d,0x04,0xdc,0x48,0x8d,0x04,0xd8]);
            c.b(&[0x48,0xc7,0x40,8,0xff,0xff,0xff,0xff]); // slot reset only on exact zero
            c.label("close_next");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"close_loop");
            c.label("close_error");
            c.b(&[0x4d,0x85,0xf6]);c.branch(&[0x0f,0x85],"close_next"); // first error wins
            c.b(&[0x49,0x89,0xc6]);c.branch(&[0xe9],"close_next");
            c.label("done");
            c.b(&[0x4c,0x89,0xf0]);
            c.label("epilogue");
            c.b(&[0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("empty");c.b(&[0x31,0xc0,0xc3]);
            c.label("invalid_saved");
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"epilogue");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_scope_start_workers_pidfd"=>{
            // Internal scheduler building block, clone-time pidfd sibling of
            // __rt_scope_start_workers: rdi=exclusive private pair table
            // (PID, fd) stride 16, rsi=count <= 64, rdx=verified worker
            // entry, rcx=live shared owner. Every pair must initially be
            // PID zero and fd -1. Current SIGCHLD disposition is checked
            // before cloning, but the caller must rule out later changes and
            // competing reapers. A successful parent clone records both the
            // PID and the clone-time descriptor before starting the next
            // worker; the child never inherits its own new descriptor and
            // returns zero without touching its private copy of the table
            // (later workers do inherit earlier workers' descriptors - the
            // caller's confinement argument must account for that). On clone
            // error return -errno and retain all successful pairs; the caller
            // MUST join and close those pairs before releasing the owner.
            // The startup gate, parent-liveness polling and callback ABI are
            // identical to the fork variant; none of the proofs are provided
            // here.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0xf7,0xc1,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57,0x48,0x83,0xec,32]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x49,0x89,0xd6,0x49,0x89,0xcf,0x31,0xdb]);
            c.label("validate_slots");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"start");
            c.b(&[0x49,0x8d,0x3c,0xdc]); // rdi = base + i*8
            c.b(&[0x48,0x83,0x7c,0xdf,0,0]);c.branch(&[0x0f,0x85],"invalid_saved"); // PID == 0
            c.b(&[0x48,0x83,0x7c,0xdf,8,0xff]);c.branch(&[0x0f,0x85],"invalid_saved"); // fd == -1
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"validate_slots");
            c.label("start");
            c.branch(&[0xe8],"sigchld_safe");c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0xb8,39,0,0,0,0x0f,0x05,0x48,0x85,0xc0]); // exact starting parent PID
            c.branch(&[0x0f,0x88],"done");c.branch(&[0x0f,0x84],"invalid_saved");
            c.b(&[0x48,0x89,0x04,0x24]); // parent PID at [rsp]
            c.b(&[0x48,0xc7,0x44,0x24,8,0,0,0,0,0x48,0xc7,0x44,0x24,16,0x80,0x96,0x98,0]); // 10ms timespec
            c.b(&[0x41,0xc7,0x47,4,0,0,0,0,0x31,0xdb]); // private gate = PENDING
            c.label("next");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"success");
            c.b(&[0x49,0x8d,0x3c,0xdc,0x48,0x8d,0x3c,0xdf,0x48,0x8d,0x77,0x08]); // pair PID slot (i*16), fd slot (+8)
            c.branch(&[0xe8],"registered_clone");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"abort_start");
            c.branch(&[0x0f,0x84],"worker");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"next");
            c.label("worker"); // acquire observes parent publication on x86 TSO
            c.b(&[0x41,0x8b,0x47,4,0x85,0xc0]);c.branch(&[0x0f,0x85],"gate_open");
            // FUTEX_WAIT on the private protocol word, but shared between
            // processes (no PRIVATE flag); relative 10ms timeout bounds how
            // long a lost/failed wake delays a parent-liveness check.
            c.b(&[0x49,0x8d,0x7f,4,0x31,0xf6,0x31,0xd2,0x4c,0x8d,0x54,0x24,8,0xb8,202,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"check_parent");
            for errno in [4u8,11u8,110u8] { // EINTR, EAGAIN, ETIMEDOUT
                c.b(&[0x48,0x83,0xf8,0u8.wrapping_sub(errno)]);c.branch(&[0x0f,0x84],"check_parent");
            }
            c.branch(&[0xe9],"worker_failed");
            c.label("check_parent");
            c.b(&[0xb8,110,0,0,0,0x0f,0x05,0x48,0x3b,0x04,0x24]); // getppid; compare original parent
            c.branch(&[0x0f,0x85],"worker_failed");c.branch(&[0xe9],"worker");
            c.label("gate_open");c.b(&[0x83,0xf8,1]);c.branch(&[0x0f,0x84],"invoke_worker");
            c.b(&[0x83,0xf8,2]);c.branch(&[0x0f,0x84],"worker_abort");
            c.branch(&[0xe9],"worker_failed");
            c.label("invoke_worker");c.b(&[0x4c,0x89,0xff,0x48,0x89,0xde,0x41,0xff,0xd6]); // callback(owner,index)
            c.b(&[0x48,0x85,0xc0,0x40,0x0f,0x95,0xc7,0x40,0x0f,0xb6,0xff]);
            c.branch(&[0xe9],"worker_exit");
            c.label("worker_failed");c.b(&[0xbf,1,0,0,0]);c.branch(&[0xe9],"worker_exit");
            c.label("worker_abort");c.b(&[0x31,0xff]); // ABORT is not a worker error
            c.label("worker_exit");
            c.b(&[0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]); // child never returns to parent flow
            c.label("abort_start");
            c.b(&[0x49,0x89,0xc5,0x41,0xc7,0x47,4,2,0,0,0]); // save clone error; publish ABORT
            c.branch(&[0xe8],"wake_gate");c.b(&[0x4c,0x89,0xe8]);c.branch(&[0xe9],"done");
            c.label("success");c.b(&[0x41,0xc7,0x47,4,1,0,0,0]); // publish RUN
            c.branch(&[0xe8],"wake_gate");c.b(&[0x31,0xc0]);c.branch(&[0xe9],"done");
            c.label("invalid_saved");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,32,0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("registered_clone");c.b(&helper("__rt_scope_clone_pidfd_registered"));
            c.label("sigchld_safe");c.b(&helper("__rt_scope_sigchld_safe"));
            c.label("wake_gate");
            // Shared FUTEX_WAKE; even an injected error cannot lose the gate
            // publication because worker waits have bounded timeouts.
            c.b(&[0x49,0x8d,0x7f,4,0xbe,1,0,0,0,0xba,0xff,0xff,0xff,0x7f,0x45,0x31,0xd2,0xb8,202,0,0,0,0x0f,0x05,0xc3]);
        }
        "__rt_scope_run_joined_pidfd"=>{
            // Internal structured pidfd composition: rdi=exclusive private
            // pair table (PID zero, fd -1), rsi=count <= 64, rdx=verified
            // callback, rcx=live owner. After any partial start, join every
            // registered child through its clone-time descriptor and only
            // then close all descriptors of the exactly joined pairs. Return
            // the start error if join+close succeed, otherwise the first join
            // or close error. On a join error nothing is closed and every
            // pair is retained (an consumed abnormal/mismatched event is an
            // unknown lifecycle, never a retry or cleanup permit). The owner
            // is never unmapped by this helper. The lexical ownership,
            // callback and process-confinement proof is NOT implemented here.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0xf7,0xc1,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x49,0x89,0xd6,0x49,0x89,0xcf,0x31,0xdb]);
            c.label("validate_slots");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"start");
            c.b(&[0x49,0x8d,0x3c,0xdc]);
            c.b(&[0x48,0x83,0x7c,0xdf,0,0]);c.branch(&[0x0f,0x85],"invalid_saved");
            c.b(&[0x48,0x83,0x7c,0xdf,8,0xff]);c.branch(&[0x0f,0x85],"invalid_saved");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"validate_slots");
            c.label("start");
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee,0x4c,0x89,0xf2,0x4c,0x89,0xf9]);
            c.branch(&[0xe8],"start_workers");c.b(&[0x49,0x89,0xc6]); // preserve start result
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee]);c.branch(&[0xe8],"wait_all");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee]);c.branch(&[0xe8],"close");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x4c,0x89,0xf0]);c.branch(&[0xe9],"done");
            c.label("invalid_saved");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("start_workers");c.b(&helper("__rt_scope_start_workers_pidfd"));
            c.label("wait_all");c.b(&helper("__rt_scope_wait_pidfd_all"));
            c.label("close");c.b(&helper("__rt_scope_close_pidfds"));
        }
        "__rt_scope_execute_private_pidfd"=>{
            // Experimental pidfd composition; internal SIR lowering remains
            // reachable only from test fixtures and mandatory verification
            // rejects it. No source API is exposed.
            // rdi=initial u32, rsi=count 0..64, rdx=confined SysV worker,
            // rcx=exclusive, aligned qword output, disjoint from all other
            // storage. The private table holds 64 (PID, pidfd) pairs
            // initialized to zero/-1. On success every child is joined via
            // waitid(P_PIDFD), every descriptor is closed, and the final u32
            // is written; on a completed failure output is untouched and
            // -errno is returned. An unresolved record (nonzero PID, or any
            // fd other than -1 after the run - including a failed close)
            // terminates the process (103), as does failed unmap (104),
            // rather than continuing with uncertain lifecycle or a descriptor
            // that might already have been reused. An abnormal or mismatched
            // child exit is retained by wait_pidfd_all and therefore fail-
            // stops here; unlike the waitpid composition it never returns
            // that ambiguity as a plain error. Caller MUST prove callback
            // confinement, output provenance, exclusive descriptor ownership,
            // no untracked forks/reapers/SIGCHLD changes and valid callback
            // ABI. This implementation does not provide those proofs.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc7]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0xf6,0xc1,7]);c.branch(&[0x0f,0x85],"invalid");
            // Five saved registers align RSP for the calls below; the extra
            // 1040 bytes are 64 private (PID, pidfd) pairs plus a qword
            // result scratch.
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
            c.b(&[0x48,0x81,0xec,0x10,0x04,0,0]);
            c.b(&[0x49,0x89,0xf4,0x49,0x89,0xd5,0x49,0x89,0xce]);
            c.branch(&[0xe8],"new");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x49,0x89,0xc7]); // r15 = private live owner
            // Zero the pair table, then initialize every fd slot to -1.
            c.b(&[0x48,0x89,0xe7,0x31,0xc0,0xb9,128,0,0,0,0xfc,0xf3,0x48,0xab]);
            c.b(&[0x48,0x89,0xe7,0xb9,64,0,0,0,0x48,0xc7,0xc0,0xff,0xff,0xff,0xff]);
            c.label("fdinit");
            c.b(&[0x48,0x89,0x47,8,0x48,0x83,0xc7,16,0xff,0xc9]);
            c.branch(&[0x0f,0x85],"fdinit");
            c.b(&[0x48,0x89,0xe7,0x4c,0x89,0xe6,0x4c,0x89,0xea,0x4c,0x89,0xf9]);
            c.branch(&[0xe8],"run");c.b(&[0x48,0x89,0xc3,0x31,0xc9]); // rbx=status
            c.label("scan");
            c.b(&[0x48,0x8d,0x04,0xcc,0x48,0x8d,0x04,0xc8]); // pair base
            c.b(&[0x48,0x83,0x38,0]);c.branch(&[0x0f,0x85],"unresolved");
            c.b(&[0x48,0x83,0x78,8,0xff]);c.branch(&[0x0f,0x85],"unresolved");
            c.b(&[0x48,0xff,0xc1,0x48,0x83,0xf9,64]);c.branch(&[0x0f,0x82],"scan");
            c.b(&[0x41,0x8b,0x07,0x48,0x89,0x84,0x24,0,4,0,0]); // read before free
            c.b(&[0x4c,0x89,0xff]);c.branch(&[0xe8],"free");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"unmap_failed");
            c.b(&[0x48,0x89,0xd8,0x48,0x85,0xdb]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x48,0x8b,0x84,0x24,0,4,0,0,0x49,0x89,0x06,0x31,0xc0]);
            c.label("done");c.b(&[0x48,0x81,0xc4,0x10,0x04,0,0,0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("unresolved");c.b(&[0xbf,103,0,0,0]);c.branch(&[0xe9],"stop");
            c.label("unmap_failed");c.b(&[0xbf,104,0,0,0]);
            c.label("stop");c.b(&[0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("new");c.b(&helper("__rt_scope_word_new"));
            c.label("run");c.b(&helper("__rt_scope_run_joined_pidfd"));
            c.label("free");c.b(&helper("__rt_scope_word_free"));
        }
        "__rt_scope_sigchld_safe"=>{
            // Internal preflight: permit only SIG_DFL without SA_NOCLDWAIT.
            // This query alone does not prevent a subsequent disposition
            // change or competing reaper; the scope must exclude both.
            // Linux x86-64 kernel sigaction: handler, flags, restorer, mask.
            c.b(&[0x48,0x83,0xec,32]);
            // Fail closed if an interceptor reports success without writing
            // either inspected field. Real rt_sigaction writes the full record.
            // This does not detect a tracer forging both a safe handler and
            // safe flags, nor rule out later disposition changes.
            c.b(&[0x48,0xc7,0x04,0x24,0xff,0xff,0xff,0xff]); // handler = invalid sentinel
            c.b(&[0x48,0xc7,0x44,0x24,8,2,0,0,0]); // flags = SA_NOCLDWAIT
            c.b(&[0xbf,17,0,0,0,0x31,0xf6,0x48,0x89,0xe2]);
            c.b(&[0x41,0xba,8,0,0,0,0xb8,13,0,0,0,0x0f,0x05]); // rt_sigaction(SIGCHLD,NULL,&old,8)
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            // rt_sigaction succeeds only with zero. Do not inspect output
            // or start children on an unexpected positive return (e.g. a
            // faulty syscall interceptor).
            c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0x3c,0x24,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xf7,0x44,0x24,8,2,0,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x31,0xc0]);c.branch(&[0xe9],"done");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,32,0xc3]);
        }
        "__rt_scope_fork_registered"=>{
            // Internal precondition: rdi points to an exclusively owned,
            // writable, initialized qword in the parent's private (not shared)
            // PID table. An empty slot is zero. fork success records the exact PID in the parent;
            // in the child return zero without modifying its table. On error
            // the slot stays empty. The caller must prevent untracked forks,
            // races, and continuation paths that bypass the matching join.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0x3f,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xb8,57,0,0,0,0x0f,0x05]); // fork
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x8e],"done"); // child or error
            c.b(&[0x48,0x89,0x07]); // record exact PID in parent
            c.label("done");c.b(&[0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_scope_execute_private"=>{
            // Structured complete-scope composition: mandatory
            // verification admits it (v1) and source spells it as
            // `std.os.futex_execute` (futex v3); malformed shapes are
            // still rejected by the verifier.
            // rdi=initial u32, rsi=count 0..64, rdx=confined SysV worker,
            // rcx=exclusive, aligned qword output, disjoint from all other
            // storage. No address or PID table is returned. On success write
            // the final u32 (zero extended) and return 0; on a completed
            // failure leave output untouched and return -errno. An unresolved
            // PID terminates the process (103), as does failed unmap (104),
            // rather than losing an owner with uncertain lifecycle.
            // Caller MUST prove callback confinement, output provenance,
            // no untracked forks/reapers/SIGCHLD changes and valid callback
            // ABI. This implementation does not provide those proofs.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc7]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0xf6,0xc1,7]);c.branch(&[0x0f,0x85],"invalid");
            // Five saved registers align RSP for the calls below; the extra
            // 528 bytes are 64 private PID slots plus a qword result scratch.
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
            c.b(&[0x48,0x81,0xec,0x10,0x02,0,0]);
            c.b(&[0x49,0x89,0xf4,0x49,0x89,0xd5,0x49,0x89,0xce]);
            c.branch(&[0xe8],"new");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x49,0x89,0xc7]); // r15 = private live owner
            c.b(&[0x48,0x89,0xe7,0x31,0xc0,0xb9,64,0,0,0,0xfc,0xf3,0x48,0xab]);
            c.b(&[0x48,0x89,0xe7,0x4c,0x89,0xe6,0x4c,0x89,0xea,0x4c,0x89,0xf9]);
            c.branch(&[0xe8],"run");c.b(&[0x48,0x89,0xc3,0x31,0xc9]); // rbx=status
            c.label("scan");c.b(&[0x48,0x83,0x3c,0xcc,0]);c.branch(&[0x0f,0x85],"unresolved");
            c.b(&[0x48,0xff,0xc1,0x48,0x83,0xf9,64]);c.branch(&[0x0f,0x82],"scan");
            c.b(&[0x41,0x8b,0x07,0x48,0x89,0x84,0x24,0,2,0,0]); // read before free
            c.b(&[0x4c,0x89,0xff]);c.branch(&[0xe8],"free");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"unmap_failed");
            c.b(&[0x48,0x89,0xd8,0x48,0x85,0xdb]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x48,0x8b,0x84,0x24,0,2,0,0,0x49,0x89,0x06,0x31,0xc0]);
            c.label("done");c.b(&[0x48,0x81,0xc4,0x10,0x02,0,0,0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("unresolved");c.b(&[0xbf,103,0,0,0]);c.branch(&[0xe9],"stop");
            c.label("unmap_failed");c.b(&[0xbf,104,0,0,0]);
            c.label("stop");c.b(&[0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("new");c.b(&helper("__rt_scope_word_new"));
            c.label("run");c.b(&helper("__rt_scope_run_joined"));
            c.label("free");c.b(&helper("__rt_scope_word_free"));
        }
        "__rt_scope_run_joined"=>{
            // Internal structured composition, same arguments/preconditions as
            // start_workers: private empty PID table, count, verified callback,
            // live owner. After any partial start, wait for every registered
            // child. Return start error if cleanup succeeds, otherwise the
            // join error. Failed/stopped entries remain in the caller's table;
            // the owner is never unmapped by this helper. Callers must retain
            // both until all entries are known joined. The lexical ownership,
            // callback and process-confinement proof is NOT implemented here.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0xf7,0xc1,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x49,0x89,0xd6,0x49,0x89,0xcf,0x31,0xdb]);
            c.label("validate_slots");c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"start");
            c.b(&[0x49,0x83,0x3c,0xdc,0]);c.branch(&[0x0f,0x85],"invalid_saved");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"validate_slots");
            c.label("start");
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee,0x4c,0x89,0xf2,0x4c,0x89,0xf9]);
            c.branch(&[0xe8],"start_workers");c.b(&[0x49,0x89,0xc6]); // preserve start result
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee]);c.branch(&[0xe8],"wait_all");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x4c,0x89,0xf0]);c.branch(&[0xe9],"done");
            c.label("invalid_saved");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("start_workers");c.b(&helper("__rt_scope_start_workers"));
            c.label("wait_all");c.b(&helper("__rt_scope_wait_all"));
        }
        "__rt_scope_start_workers"=>{
            // Internal scheduler building block: rdi=exclusive private qword
            // PID table, rsi=count <= 64, rdx=verified worker entry, rcx=live
            // shared owner. All slots must initially be zero; current SIGCHLD
            // disposition is checked before forking, but the caller must rule
            // out later changes and competing reapers. A successful
            // parent fork records its PID before starting the next worker.
            // On fork error return -errno and retain all successful entries;
            // the caller MUST join those entries before releasing the owner.
            // Owner page offset 4 is a private startup gate, reserved from
            // callbacks. Workers wait until all forks succeed or abort without
            // invoking callbacks on partial start. No previous worker may
            // still access the gate when a group starts. A bounded shared futex
            // wait periodically checks parent PID and aborts if reparented;
            // wake failures cannot strand a waiter beyond the next timeout.
            // This is not general crash recovery or cancellation.
            // The callback (owner,index)->int obeys the x86-64 SysV ABI,
            // cannot escape or fork participants, and returns 0 on success.
            // None of these are proved here.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0xf7,0xc1,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57,0x48,0x83,0xec,32]);
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x49,0x89,0xd6,0x49,0x89,0xcf,0x31,0xdb]);
            c.label("validate_slots");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"start");
            c.b(&[0x49,0x83,0x3c,0xdc,0]);c.branch(&[0x0f,0x85],"invalid_saved");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"validate_slots");
            c.label("start");
            c.branch(&[0xe8],"sigchld_safe");c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0xb8,39,0,0,0,0x0f,0x05,0x48,0x85,0xc0]); // exact starting parent PID
            c.branch(&[0x0f,0x88],"done");c.branch(&[0x0f,0x84],"invalid_saved");
            c.b(&[0x48,0x89,0x04,0x24]); // parent PID at [rsp]
            c.b(&[0x48,0xc7,0x44,0x24,8,0,0,0,0,0x48,0xc7,0x44,0x24,16,0x80,0x96,0x98,0]); // 10ms timespec
            c.b(&[0x41,0xc7,0x47,4,0,0,0,0,0x31,0xdb]); // private gate = PENDING
            c.label("next");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"success");
            c.b(&[0x49,0x8d,0x3c,0xdc]);c.branch(&[0xe8],"registered_fork");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"abort_start");
            c.branch(&[0x0f,0x84],"worker");
            c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"next");
            c.label("worker"); // acquire observes parent publication on x86 TSO
            c.b(&[0x41,0x8b,0x47,4,0x85,0xc0]);c.branch(&[0x0f,0x85],"gate_open");
            // FUTEX_WAIT on the private protocol word, but shared between
            // processes (no PRIVATE flag); relative 10ms timeout bounds how
            // long a lost/failed wake delays a parent-liveness check.
            c.b(&[0x49,0x8d,0x7f,4,0x31,0xf6,0x31,0xd2,0x4c,0x8d,0x54,0x24,8,0xb8,202,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"check_parent");
            for errno in [4u8,11u8,110u8] { // EINTR, EAGAIN, ETIMEDOUT
                c.b(&[0x48,0x83,0xf8,0u8.wrapping_sub(errno)]);c.branch(&[0x0f,0x84],"check_parent");
            }
            c.branch(&[0xe9],"worker_failed");
            c.label("check_parent");
            c.b(&[0xb8,110,0,0,0,0x0f,0x05,0x48,0x3b,0x04,0x24]); // getppid; compare original parent
            c.branch(&[0x0f,0x85],"worker_failed");c.branch(&[0xe9],"worker");
            c.label("gate_open");c.b(&[0x83,0xf8,1]);c.branch(&[0x0f,0x84],"invoke_worker");
            c.b(&[0x83,0xf8,2]);c.branch(&[0x0f,0x84],"worker_abort");
            c.branch(&[0xe9],"worker_failed");
            c.label("invoke_worker");c.b(&[0x4c,0x89,0xff,0x48,0x89,0xde,0x41,0xff,0xd6]); // callback(owner,index)
            c.b(&[0x48,0x85,0xc0,0x40,0x0f,0x95,0xc7,0x40,0x0f,0xb6,0xff]);
            c.branch(&[0xe9],"worker_exit");
            c.label("worker_failed");c.b(&[0xbf,1,0,0,0]);c.branch(&[0xe9],"worker_exit");
            c.label("worker_abort");c.b(&[0x31,0xff]); // ABORT is not a worker error
            c.label("worker_exit");
            c.b(&[0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]); // child never returns to parent flow
            c.label("abort_start");
            c.b(&[0x49,0x89,0xc5,0x41,0xc7,0x47,4,2,0,0,0]); // save fork error; publish ABORT
            c.branch(&[0xe8],"wake_gate");c.b(&[0x4c,0x89,0xe8]);c.branch(&[0xe9],"done");
            c.label("success");c.b(&[0x41,0xc7,0x47,4,1,0,0,0]); // publish RUN
            c.branch(&[0xe8],"wake_gate");c.b(&[0x31,0xc0]);c.branch(&[0xe9],"done");
            c.label("invalid_saved");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,32,0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("registered_fork");c.b(&helper("__rt_scope_fork_registered"));
            c.label("sigchld_safe");c.b(&helper("__rt_scope_sigchld_safe"));
            c.label("wake_gate");
            // Shared FUTEX_WAKE; even an injected error cannot lose the gate
            // publication because worker waits have bounded timeouts.
            c.b(&[0x49,0x8d,0x7f,4,0xbe,1,0,0,0,0xba,0xff,0xff,0xff,0x7f,0x45,0x31,0xd2,0xb8,202,0,0,0,0x0f,0x05,0xc3]);
        }
        "__rt_scope_wait_all"=>{
            // Internal precondition: rdi points to an exclusively owned,
            // private writable array of count initialized qwords; count <= 64.
            // Each nonzero entry is a child PID recorded by the parent.
            // Reap exact PIDs, retry EINTR, clear only successful entries, and
            // continue after errors. Return first error or -EIO if any child
            // exited abnormally; a nonzero entry is never proof of termination.
            // A raw array is NOT a source capability or an ownership proof.
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,7]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x48,0x83,0xec,8]); // save callee-saved regs
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x31,0xdb,0x45,0x31,0xf6]); // r12=base r13=count rbx=i r14=error
            c.label("next");
            c.b(&[0x4c,0x39,0xeb]);c.branch(&[0x0f,0x83],"done"); // cmp i,count
            c.b(&[0x49,0x8b,0x3c,0xdc,0x48,0x85,0xff]); // rdi=entries[i]
            c.branch(&[0x0f,0x84],"advance");
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x8c],"bad_pid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x8f],"bad_pid");
            c.label("wait");
            // Reset on each attempt, including EINTR: a fabricated positive
            // PID with no status write must not clear a still-live PID slot.
            c.b(&[0xc7,0x04,0x24,0x7f,0,0,0]); // nonterminal sentinel
            c.b(&[0x48,0x89,0xe6,0x31,0xd2,0x45,0x31,0xd2,0xb8,61,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"wait");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"record_error");
            c.b(&[0x48,0x39,0xf8]);c.branch(&[0x0f,0x85],"bad_status");
            // Traced children may report a stop even without WUNTRACED.
            // Stopped/continued status is not proof of termination.
            c.b(&[0x8b,0x04,0x24,0x83,0xe0,0x7f,0x83,0xf8,0x7f]);
            c.branch(&[0x0f,0x84],"bad_status");
            c.b(&[0x49,0xc7,0x04,0xdc,0,0,0,0]); // clear only an exactly reaped terminal child
            c.b(&[0x83,0x3c,0x24,0]);c.branch(&[0x0f,0x85],"bad_status");
            c.branch(&[0xe9],"advance");
            c.label("bad_pid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]); // -EINVAL
            c.branch(&[0xe9],"record_error");
            c.label("bad_status");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]); // -EIO
            c.label("record_error");
            c.b(&[0x4d,0x85,0xf6]);c.branch(&[0x0f,0x85],"advance");
            c.b(&[0x49,0x89,0xc6]); // first error wins
            c.label("advance");c.b(&[0x48,0xff,0xc3]);c.branch(&[0xe9],"next");
            c.label("done");
            c.b(&[0x4c,0x89,0xf0,0x48,0x83,0xc4,8,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("empty");c.b(&[0x31,0xc0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        // These helpers are internal building blocks, not source intrinsics.
        // The caller must establish a live, exclusively managed MAP_SHARED
        // word and must not pass arbitrary pointers. They do not provide that
        // ownership proof themselves.
        "__rt_scope_join_and_drop"=>{
            // Internal composition only: rdi=owner, rsi=exclusive private PID
            // table, rdx=count, rcx=exclusive private writable status slot,
            // disjoint from owner and table, r8=len. A failed/incomplete join
            // retains the owner; only successful
            // exact joins permit unmap. Caller must still rule out untracked
            // participants, competing reapers and PID reuse.
            c.b(&[0x4d,0x85,0xc0]);c.branch(&[0x0f,0x88],"bad_status");
            c.b(&[0x49,0x83,0xf8,1]);c.branch(&[0x0f,0x82],"bad_status");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"bad_status");
            c.b(&[0xf6,0xc1,7]);c.branch(&[0x0f,0x85],"bad_status");
            c.b(&[0x53,0x41,0x54,0x41,0x55]); // align stack and save callee-saved regs
            c.b(&[0x49,0x89,0xfc,0x49,0x89,0xcd,0x48,0x89,0xf7,0x48,0x89,0xd6]);
            c.branch(&[0xe8],"join");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"join_failed");
            c.b(&[0x4c,0x89,0xe7,0x4c,0x89,0xee,0xba,1,0,0,0]);
            c.branch(&[0xe8],"drop");c.branch(&[0xe9],"done");
            c.label("join_failed");c.b(&[0x49,0x89,0x45,0,0x4c,0x89,0xe0]);
            c.label("done");c.b(&[0x41,0x5d,0x41,0x5c,0x5b,0xc3]);
            c.label("bad_status");c.b(&[0x48,0x89,0xf8,0xc3]);
            // Embedded private subroutines share the exact implementations
            // tested independently; no runtime symbol relocation is needed.
            c.label("join");c.b(&helper("__rt_scope_wait_all"));
            c.label("drop");c.b(&helper("__rt_scope_word_drop_checked"));
        }
        "__rt_scope_word_create_checked"=>{
            // rdi=initial u32, rsi=status pointer, rdx=status length. The
            // caller proves writable, disjoint status storage. Return an
            // opaque pointer on success, zero on failure; publish -errno in
            // status[0]. Invalid status returns zero without touching it.
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad_status");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x82],"bad_status");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"bad_status");
            c.b(&[0x40,0xf6,0xc6,7]);c.branch(&[0x0f,0x85],"bad_status");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc7]);c.branch(&[0x0f,0x87],"bad_initial");
            c.b(&[0x56,0x57,0x31,0xff,0xbe,0,0x10,0,0,0xba,3,0,0,0]);
            c.b(&[0x41,0xba,0x21,0,0,0,0x49,0xc7,0xc0,0xff,0xff,0xff,0xff,0x45,0x31,0xc9]);
            c.b(&[0xb8,9,0,0,0,0x0f,0x05,0x48,0x3d,0x01,0xf0,0xff,0xff]);
            c.branch(&[0x0f,0x83],"map_error");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"zero_mapping");
            c.b(&[0x8b,0x14,0x24,0x89,0x10,0x48,0x8b,0x4c,0x24,8]);
            c.b(&[0x48,0xc7,0x01,0,0,0,0]);c.branch(&[0xe9],"done");
            c.label("zero_mapping");
            // Address zero cannot be represented by the owner sentinel. If
            // the kernel returned it, do not lose an unrepresentable live
            // mapping: publish failure only after successful cleanup.
            c.b(&[0x31,0xff,0xbe,0,0x10,0,0,0xb8,11,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"zero_cleanup_failed");
            c.b(&[0x48,0xc7,0xc0,0xf4,0xff,0xff,0xff]); // -ENOMEM
            c.label("map_error");
            c.b(&[0x48,0x8b,0x4c,0x24,8,0x48,0x89,0x01,0x31,0xc0]);
            c.label("done");c.b(&[0x48,0x83,0xc4,16,0xc3]);
            c.label("bad_initial");c.b(&[0x48,0xc7,0x06,0xea,0xff,0xff,0xff]);
            c.label("bad_status");c.b(&[0x31,0xc0,0xc3]);
            // Private fail-stop, not a public API contract. A failed or
            // unexpected munmap result leaves the zero-address ownership
            // uncertain and cannot be returned through the owner sentinel.
            c.label("zero_cleanup_failed");c.b(&[0xbf,104,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        }
        "__rt_scope_word_drop_checked"=>{
            // rdi=exclusive owner, rsi=status pointer, rdx=status length.
            // Return zero after successful unmap or the unchanged owner on
            // failure. The caller must prove no live child or waiter remains.
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad_status");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x82],"bad_status");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"bad_status");
            c.b(&[0x40,0xf6,0xc6,7]);c.branch(&[0x0f,0x85],"bad_status");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0xf7,0xc7,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"bad_owner");
            c.b(&[0x57,0x56,0xbe,0,0x10,0,0,0xb8,11,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"unmapped");
            c.branch(&[0x0f,0x88],"failed");
            c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]); // unexpected positive -> -EIO
            c.label("failed");c.b(&[0x48,0x8b,0x0c,0x24,0x48,0x89,0x01,0x48,0x8b,0x44,0x24,8]);
            c.branch(&[0xe9],"finish");
            c.label("unmapped");c.b(&[0x48,0x8b,0x0c,0x24,0x48,0xc7,0x01,0,0,0,0,0x31,0xc0]);
            c.label("finish");c.b(&[0x48,0x83,0xc4,16,0xc3]);
            c.label("bad_owner");c.b(&[0x48,0xc7,0x06,0xea,0xff,0xff,0xff,0x48,0x89,0xf8,0xc3]);
            c.label("empty");c.b(&[0x48,0xc7,0x06,0,0,0,0,0x31,0xc0,0xc3]);
            c.label("bad_status");c.b(&[0x48,0x89,0xf8,0xc3]);
        }
        "__rt_scope_word_new"=>{
            // One page for a zero-aliased, naturally aligned shared word.
            // rdi = initial u32; return mapping pointer or -errno.
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc7]);
            c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x57,0x31,0xff,0xbe,0,0x10,0,0,0xba,3,0,0,0]);
            c.b(&[0x41,0xba,0x21,0,0,0,0x49,0xc7,0xc0,0xff,0xff,0xff,0xff,0x45,0x31,0xc9]);
            c.b(&[0xb8,9,0,0,0,0x0f,0x05]); // mmap anonymous shared
            c.b(&[0x48,0x3d,0x01,0xf0,0xff,0xff]); // error range >= -4095
            c.branch(&[0x0f,0x83],"done");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"zero_mapping");
            c.b(&[0x8b,0x14,0x24,0x89,0x10]); // initialize before publication
            c.branch(&[0xe9],"done");
            c.label("zero_mapping"); // address zero cannot be a capability
            c.b(&[0x31,0xff,0xbe,0,0x10,0,0,0xb8,11,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"zero_cleanup_failed");
            c.b(&[0x48,0xc7,0xc0,0xf4,0xff,0xff,0xff]); // -ENOMEM
            c.label("done");c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            // A failed cleanup cannot be represented as a recoverable owner.
            c.label("zero_cleanup_failed");c.b(&[0xbf,104,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        }
        "__rt_scope_word_free"=>{
            // Internal precondition: exact live mapping, no participants.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0xf7,0xc7,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xbe,0,0x10,0,0,0xb8,11,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_scope_word_load"|"__rt_scope_word_store"|"__rt_scope_word_cas"|"__rt_scope_word_wait"|"__rt_scope_word_wake"=>{
            // The alignment/null checks are defense in depth, not provenance.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x40,0xf6,0xc7,3]);c.branch(&[0x0f,0x85],"invalid");
            if name!="__rt_scope_word_load" {
                let max=if name=="__rt_scope_word_wake" {0x7fffffff_u32} else {0xffffffff_u32};
                c.b(&[0xb8]);c.b(&max.to_le_bytes());c.b(&[0x48,0x39,0xc6]);
                c.branch(&[0x0f,0x87],"invalid");
                if name=="__rt_scope_word_cas" {
                    c.b(&[0x48,0x39,0xc2]); // cmp desired, UINT32_MAX
                    c.branch(&[0x0f,0x87],"invalid");
                }
            }
            match name {
                "__rt_scope_word_load"=>c.b(&[0x8b,0x07,0xc3]), // aligned x86 load, zero extend
                "__rt_scope_word_store"=>c.b(&[0x87,0x37,0x31,0xc0,0xc3]), // xchg, seq-cst
                "__rt_scope_word_cas"=>c.b(&[0x89,0xf0,0xf0,0x0f,0xb1,0x17,0xc3]), // locked cmpxchg; old u32 in eax
                _=>{
                    c.b(&[0x89,0xf2]); // val/count -> edx
                    c.b(&[0xbe,if name=="__rt_scope_word_wait" {0} else {1},0,0,0]); // shared FUTEX_WAIT/WAKE
                    c.b(&[0x45,0x31,0xd2,0xb8,202,0,0,0,0x0f,0x05,0xc3]); // no timeout; return raw errno
                }
            }
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_sched_spawn" | "__rt_sched_poll" | "__rt_sched_value" | "__rt_sched_yield"
        | "__rt_sched_select2" | "__rt_sched_select3" | "__rt_sched_run" | "__rt_sched_cancel"
        | "__rt_sched_io_poll" => {
            return crate::async_scheduler_x86::helper(name);
        }
        "__rt_sched_mmap" | "__rt_sched_fork" | "__rt_sched_wait" | "__rt_sched_load"
        | "__rt_sched_store" | "__rt_sched_workers" => {
            return crate::par_threads_x86::helper(name);
        }
        "__rt_chan_create" | "__rt_chan_send" | "__rt_chan_receive" | "__rt_chan_close" => {
            return crate::async_channels_x86::helper(name);
        }
        "__rt_host_clock_read"=>{
            // rdi=clock id, rsi=caller bytes, rdx=capacity. Accept only
            // CLOCK_REALTIME, CLOCK_MONOTONIC and CLOCK_BOOTTIME; reject wide ids before truncation.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,7]);c.branch(&[0x0f,0x85],"invalid");
            c.label("valid_id");c.b(&[0x48,0x83,0xfa,16]);c.branch(&[0x0f,0x82],"invalid");
            // Kernel writes a private timespec. Publish exactly 16 bytes only
            // on success; error paths never read uninitialized stack bytes.
            c.b(&[0x56,0x48,0x83,0xec,16,0x48,0x89,0xe6]);
            c.label("clock");c.b(&[0xb8,228,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"clock");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done");
            c.b(&[0x48,0x8b,0x54,0x24,16,0x48,0x8b,0x04,0x24,0x48,0x89,0x02]);
            c.b(&[0x48,0x8b,0x44,0x24,8,0x48,0x89,0x42,8,0xb8,16,0,0,0]);
            c.label("done");c.b(&[0x48,0x83,0xc4,24,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_run"|"__rt_host_run_at"=>return process_run(name=="__rt_host_run_at"),
        "__rt_host_signal"=>{
            // rdi=positive pid, rsi=signal 1..64. Never retry kill on EINTR:
            // delivery may already have happened and repeating is observable.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,62,0,0,0,0x0f,0x05,0xc3]); // kill(pid, signal)
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_poll_one"=>{
            // rdi=fd, rsi=validated poll event mask, rdx=timeout milliseconds
            // (-1 means infinite). A private, initialized kernel pollfd and
            // timespec live on the stack; return -errno or pack count in low
            // 32 bits and uint16 revents in bits 32..47. No EINTR retry: a
            // relative timeout must not silently restart with a longer wait.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x84],"events_ok");
            c.b(&[0x48,0x83,0xfe,2]);c.branch(&[0x0f,0x84],"events_ok");
            c.b(&[0x48,0x83,0xfe,4]);c.branch(&[0x0f,0x84],"events_ok");
            c.b(&[0x48,0x83,0xfe,5]);c.branch(&[0x0f,0x85],"invalid");
            c.label("events_ok");
            c.b(&[0x48,0x83,0xfa,0xff]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,32,0x89,0x3c,0x24,0x66,0x89,0x74,0x24,4,0x66,0xc7,0x44,0x24,6,0,0]);
            c.b(&[0x48,0x83,0xfa,0xff]);c.branch(&[0x0f,0x84],"infinite");
            // Convert ms to struct timespec without overflow (timeout is <= INT_MAX).
            c.b(&[0x48,0x89,0xd0,0x31,0xd2,0xb9,0xe8,3,0,0,0x48,0xf7,0xf1,0x48,0x89,0x44,0x24,8]);
            c.b(&[0x48,0x69,0xd2,0x40,0x42,0x0f,0,0x48,0x89,0x54,0x24,16,0x48,0x8d,0x54,0x24,8]);
            c.branch(&[0xe9],"invoke");
            c.label("infinite");c.b(&[0x31,0xd2]);
            c.label("invoke");
            // ppoll(pollfd*, 1, timespec-or-NULL, NULL, sizeof(kernel_sigset_t))
            c.b(&[0x48,0x89,0xe7,0xbe,1,0,0,0,0x45,0x31,0xd2,0x41,0xb8,8,0,0,0,0xb8,15,1,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"timeout");
            c.b(&[0x0f,0xb7,0x4c,0x24,6,0x48,0xc1,0xe1,32,0x48,0x09,0xc8]);
            c.label("done");c.b(&[0x48,0x83,0xc4,32,0xc3]);
            c.label("timeout");c.b(&[0x31,0xc0]);c.branch(&[0xe9],"done");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_poll_many"=>{
            // rdi=initialized writable pollfd byte buffer, rsi=capacity,
            // rdx=fd count (<=64), rcx=timeout ms. The kernel may write only
            // count*8 bytes after validating that extent against capacity.
            // revents are zeroed before ppoll, and timeout-ms is converted in
            // private stack storage. EINTR propagates without restarting.
            c.b(&[0x48,0x83,0xfa,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xf9,0xff]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xf9,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xd0,0x48,0xc1,0xe0,3,0x48,0x39,0xf0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,48,0x48,0x89,0x3c,0x24,0x48,0x89,0x54,0x24,8,0x48,0x89,0x4c,0x24,16]);
            // Clear all output fields before passing the initialized record set.
            c.b(&[0x48,0x8b,0x3c,0x24,0x48,0x8b,0x4c,0x24,8]);
            c.label("clear_loop");c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"cleared");
            c.b(&[0x66,0xc7,0x47,6,0,0,0x48,0x83,0xc7,8,0x48,0xff,0xc9]);c.branch(&[0xe9],"clear_loop");
            c.label("cleared");
            c.b(&[0x48,0x83,0x7c,0x24,16,0xff]);c.branch(&[0x0f,0x84],"infinite");
            // Convert nonnegative milliseconds to {seconds,nanoseconds}.
            c.b(&[0x48,0x8b,0x44,0x24,16,0x31,0xd2,0xb9,0xe8,3,0,0,0x48,0xf7,0xf1,0x48,0x89,0x44,0x24,24]);
            c.b(&[0x48,0x69,0xd2,0x40,0x42,0x0f,0,0x48,0x89,0x54,0x24,32,0x48,0x8d,0x54,0x24,24]);
            c.branch(&[0xe9],"invoke");
            c.label("infinite");c.b(&[0x31,0xd2]);
            c.label("invoke");
            c.b(&[0x48,0x8b,0x3c,0x24,0x48,0x8b,0x74,0x24,8,0x45,0x31,0xd2,0x41,0xb8,8,0,0,0,0xb8,15,1,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xc4,48,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_pidfd_open"=>{
            // pidfd_open(pid, 0); the kernel supplies a close-on-exec descriptor.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x31,0xf6,0xb8,0xb2,1,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_pidfd_send_signal"=>{
            // pidfd_send_signal(fd, signal, NULL, 0); never retry after EINTR.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x31,0xd2,0x45,0x31,0xd2,0xb8,0xa8,1,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_xattr_get"|"__rt_host_xattr_set"|"__rt_host_xattr_remove"=>{
            // Name is a validated str view; enforce user.* even for raw SIR.
            // get/set ABI: name ptr/len, byte ptr/len, fd, optional mode.
            if name=="__rt_host_xattr_remove" {c.b(&[0x49,0x89,0xd0]);}
            c.b(&[0x48,0x83,0xfe,6]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xfe,255,0,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x81,0xf8,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            if name!="__rt_host_xattr_remove" {
                c.b(&[0x48,0x81,0xf9,0,0,1,0]);c.branch(&[0x0f,0x87],"invalid");
                if name=="__rt_host_xattr_set" {c.b(&[0x49,0x83,0xf9,2]);c.branch(&[0x0f,0x87],"invalid");}
            }
            c.b(&[0x81,0x3f,0x75,0x73,0x65,0x72]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x80,0x7f,4,0x2e]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x81,0xec,0x40,1,0,0]); // 320 bytes, private name & args
            c.b(&[0x4c,0x89,0x84,0x24,0,1,0,0,0x48,0x89,0x94,0x24,8,1,0,0,0x48,0x89,0x8c,0x24,16,1,0,0,0x4c,0x89,0x8c,0x24,24,1,0,0,0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid_stack");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x8b,0xbc,0x24,0,1,0,0,0x48,0x89,0xe6]);
            if name!="__rt_host_xattr_remove" {c.b(&[0x48,0x8b,0x94,0x24,8,1,0,0,0x4c,0x8b,0x94,0x24,16,1,0,0]);}
            if name=="__rt_host_xattr_set" {c.b(&[0x4c,0x8b,0x84,0x24,24,1,0,0]);}
            c.label("invoke");c.b(&[0xb8,if name=="__rt_host_xattr_get" {193} else if name=="__rt_host_xattr_set" {190} else {199},0,0,0,0x0f,0x05]);
            if name=="__rt_host_xattr_get" {c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"invoke");}
            c.b(&[0x48,0x81,0xc4,0x40,1,0,0,0xc3]);
            c.label("invalid_stack");c.b(&[0x48,0x81,0xc4,0x40,1,0,0]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_xattr_list"=>{
            // fd, output ptr/length. Zero length queries kernel-required size.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xfa,0,0,1,0]);c.branch(&[0x0f,0x87],"invalid");
            c.label("invoke");c.b(&[0xb8,196,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"invoke");c.b(&[0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_xattr_path_get" => {
            // rdi=path ptr/len, rdx=name ptr/len, r8=out ptr/len (getxattr).
            // Private NUL-terminated stack copies of path (4096B) and name
            // (256B); validated path 1..4095, name 6..255 user.*, output
            // <=65536 before any copy. All syscall arguments are reloaded
            // from saved slots at invoke (size in r10, the 4th syscall
            // argument register), so the EINTR retry is self-contained.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     f0 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     f0 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    f0 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    f0 <invalid>
            c.b(&[73,129,249,0,0,1,0]); // cmp    r9,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[76,137,132,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],r8
            c.b(&[76,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],r9
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.label("invoke");
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[72,139,148,36,32,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1120]
            c.b(&[76,139,148,36,40,17,0,0]); // mov    r10,QWORD PTR [rsp+0x1128]
            c.b(&[184,191,0,0,0]); // mov    eax,0xbf
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     bf <invoke>
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_lpath_get" => {
            // lgetxattr twin of __rt_host_xattr_path_get (link itself).
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     f0 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     f0 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    f0 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    f0 <invalid>
            c.b(&[73,129,249,0,0,1,0]); // cmp    r9,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     f0 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[76,137,132,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],r8
            c.b(&[76,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],r9
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.label("invoke");
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[72,139,148,36,32,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1120]
            c.b(&[76,139,148,36,40,17,0,0]); // mov    r10,QWORD PTR [rsp+0x1128]
            c.b(&[184,192,0,0,0]); // mov    eax,0xc0
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     bf <invoke>
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_path_set" => {
            // rdi=path ptr/len, rdx=name ptr/len, r8=value ptr/len,
            // r10=closed mode flags 0..=2 (setxattr). Mutation: never
            // retried, so an interrupted request stays observable.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     107 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     107 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    107 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    107 <invalid>
            c.b(&[73,129,249,0,0,1,0]); // cmp    r9,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[76,137,208]); // mov    rax,r10
            c.b(&[72,131,248,2]); // cmp    rax,0x2
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[76,137,132,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],r8
            c.b(&[76,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],r9
            c.b(&[72,137,132,36,48,17,0,0]); // mov    QWORD PTR [rsp+0x1130],rax
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[72,139,148,36,32,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1120]
            c.b(&[76,139,148,36,40,17,0,0]); // mov    r10,QWORD PTR [rsp+0x1128]
            c.b(&[76,139,132,36,48,17,0,0]); // mov    r8,QWORD PTR [rsp+0x1130]
            c.b(&[184,188,0,0,0]); // mov    eax,0xbc
            c.b(&[15,5]); // syscall
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_lpath_set" => {
            // lsetxattr twin of __rt_host_xattr_path_set.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     107 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     107 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    107 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    107 <invalid>
            c.b(&[73,129,249,0,0,1,0]); // cmp    r9,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[76,137,208]); // mov    rax,r10
            c.b(&[72,131,248,2]); // cmp    rax,0x2
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[76,137,132,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],r8
            c.b(&[76,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],r9
            c.b(&[72,137,132,36,48,17,0,0]); // mov    QWORD PTR [rsp+0x1130],rax
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[72,139,148,36,32,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1120]
            c.b(&[76,139,148,36,40,17,0,0]); // mov    r10,QWORD PTR [rsp+0x1128]
            c.b(&[76,139,132,36,48,17,0,0]); // mov    r8,QWORD PTR [rsp+0x1130]
            c.b(&[184,189,0,0,0]); // mov    eax,0xbd
            c.b(&[15,5]); // syscall
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_path_list" => {
            // rdi=path ptr/len, rdx=out ptr/len (listxattr). Zero output
            // length is the kernel size query. EINTR retried like get.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     8d <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     8d <invalid>
            c.b(&[72,129,249,0,0,1,0]); // cmp    rcx,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     8d <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],rdx
            c.b(&[72,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],rcx
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.label("invoke");
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,139,180,36,32,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1120]
            c.b(&[72,139,148,36,40,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1128]
            c.b(&[184,194,0,0,0]); // mov    eax,0xc2
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     60 <invoke>
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_lpath_list" => {
            // llistxattr twin of __rt_host_xattr_path_list.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     8d <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     8d <invalid>
            c.b(&[72,129,249,0,0,1,0]); // cmp    rcx,0x10000
            c.branch(&[0x0f,0x87],"invalid"); // ja     8d <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,32,17,0,0]); // mov    QWORD PTR [rsp+0x1120],rdx
            c.b(&[72,137,140,36,40,17,0,0]); // mov    QWORD PTR [rsp+0x1128],rcx
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.label("invoke");
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,139,180,36,32,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1120]
            c.b(&[72,139,148,36,40,17,0,0]); // mov    rdx,QWORD PTR [rsp+0x1128]
            c.b(&[184,195,0,0,0]); // mov    eax,0xc3
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     60 <invoke>
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_path_remove" => {
            // rdi=path ptr/len, rdx=name ptr/len (removexattr). Mutation:
            // never retried.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     b9 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     b9 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     b9 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     b9 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    b9 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    b9 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[184,197,0,0,0]); // mov    eax,0xc5
            c.b(&[15,5]); // syscall
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_xattr_lpath_remove" => {
            // lremovexattr twin of __rt_host_xattr_path_remove.
            c.b(&[72,133,246]); // test   rsi,rsi
            c.branch(&[0x0f,0x84],"invalid"); // je     b9 <invalid>
            c.b(&[72,129,254,255,15,0,0]); // cmp    rsi,0xfff
            c.branch(&[0x0f,0x87],"invalid"); // ja     b9 <invalid>
            c.b(&[72,131,249,6]); // cmp    rcx,0x6
            c.branch(&[0x0f,0x82],"invalid"); // jb     b9 <invalid>
            c.b(&[72,129,249,255,0,0,0]); // cmp    rcx,0xff
            c.branch(&[0x0f,0x87],"invalid"); // ja     b9 <invalid>
            c.b(&[129,58,117,115,101,114]); // cmp    DWORD PTR [rdx],0x72657375
            c.branch(&[0x0f,0x85],"invalid"); // jne    b9 <invalid>
            c.b(&[128,122,4,46]); // cmp    BYTE PTR [rdx+0x4],0x2e
            c.branch(&[0x0f,0x85],"invalid"); // jne    b9 <invalid>
            c.b(&[72,129,236,64,17,0,0]); // sub    rsp,0x1140
            c.b(&[72,137,188,36,0,17,0,0]); // mov    QWORD PTR [rsp+0x1100],rdi
            c.b(&[72,137,180,36,8,17,0,0]); // mov    QWORD PTR [rsp+0x1108],rsi
            c.b(&[72,137,148,36,16,17,0,0]); // mov    QWORD PTR [rsp+0x1110],rdx
            c.b(&[72,137,140,36,24,17,0,0]); // mov    QWORD PTR [rsp+0x1118],rcx
            c.b(&[72,139,180,36,0,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1100]
            c.b(&[72,139,140,36,8,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1108]
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,139,180,36,16,17,0,0]); // mov    rsi,QWORD PTR [rsp+0x1110]
            c.b(&[72,139,140,36,24,17,0,0]); // mov    rcx,QWORD PTR [rsp+0x1118]
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[252]); // cld
            c.b(&[243,164]); // rep movs BYTE PTR es:[rdi],BYTE PTR ds:[rsi]
            c.b(&[198,7,0]); // mov    BYTE PTR [rdi],0x0
            c.b(&[72,141,188,36,0,1,0,0]); // lea    rdi,[rsp+0x100]
            c.b(&[72,141,52,36]); // lea    rsi,[rsp]
            c.b(&[184,198,0,0,0]); // mov    eax,0xc6
            c.b(&[15,5]); // syscall
            c.b(&[72,129,196,64,17,0,0]); // add    rsp,0x1140
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_inotify_open"=>{
            // One closed mode: nonblocking and close-on-exec at creation.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xbf,0,8,8,0,0xb8,0x26,1,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_inotify_add"=>{
            // rdi=path, rsi=length, rdx=fd, rcx=event mask. Copy into
            // private NUL-terminated stack storage; do not retry mutation.
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0xf9,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x89,0xd0,0x49,0x89,0xc9,0x48,0x81,0xec,0,0x10,0,0,0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid_stack");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x4c,0x89,0xc7,0x48,0x89,0xe6,0x44,0x89,0xca,0xb8,0xfe,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x81,0xc4,0,0x10,0,0,0xc3]);
            c.label("invalid_stack");c.b(&[0x48,0x81,0xc4,0,0x10,0,0]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_inotify_remove"=>{
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_fd_dup3"=>{
            // Validate both descriptors before kernel int conversion.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0xba,0,0,8,0,0xb8,0x24,1,0,0,0x0f,0x05,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_fd_pipe"=>{
            // pipe2(int[2], O_CLOEXEC | optional O_NONBLOCK) in private stack.
            // EINTR and all errors are returned, never retried.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xfe,0x48,0xc1,0xe6,11,0x48,0x81,0xce,0,0,8,0]);
            c.b(&[0x48,0x83,0xec,24,0x48,0x89,0xe7,0xb8,37,1,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"cleanup");
            c.b(&[0x8b,0x04,0x24,0x8b,0x54,0x24,4,0x48,0xc1,0xe2,32,0x48,0x09,0xd0]);
            c.label("cleanup");c.b(&[0x48,0x83,0xc4,24,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_fd_dup"|"__rt_host_fd_sync"|"__rt_host_fd_data_sync"=>{
            // Validate the full 64-bit input before the kernel truncates the FD.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"bad_fd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"bad_fd");
            if name=="__rt_host_fd_dup" {
                // F_DUPFD_CLOEXEC, minimum 0. Do not retry creation after EINTR.
                c.b(&[0xbe,0x06,0x04,0,0,0x31,0xd2,0xb8,72,0,0,0,0x0f,0x05,0xc3]);
            } else {
                // Report EINTR to the caller; do not silently restart persistence.
                let nr=if name=="__rt_host_fd_sync" {74} else {75};
                c.b(&[0xb8,nr,0,0,0,0x0f,0x05,0xc3]);
            }
            c.label("bad_fd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_memfd_create"=>{
            // rdi=name bytes, rsi=length. A private NUL-terminated copy and
            // fixed MFD_CLOEXEC|MFD_ALLOW_SEALING; never retry creation.
            c.b(&[0x48,0x81,0xfe,249,0,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xec,0,1,0,0,0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid_stack");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe7,0xbe,3,0,0,0,0xb8,0x3f,1,0,0,0x0f,0x05]);
            c.b(&[0x48,0x81,0xc4,0,1,0,0,0xc3]);
            c.label("invalid_stack");c.b(&[0x48,0x81,0xc4,0,1,0,0]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_memfd_get_seals"|"__rt_host_memfd_add_seal"=>{
            // fcntl F_GET_SEALS/F_ADD_SEALS, with a closed single seal bit.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            if name=="__rt_host_memfd_add_seal" {
                for seal in [1u8,2,4,8,16] {c.b(&[0x48,0x83,0xfe,seal]);c.branch(&[0x0f,0x84],"valid_seal");}
                c.branch(&[0xe9],"invalid");
                c.label("valid_seal");c.b(&[0x89,0xf2,0xbe,9,4,0,0]); // F_ADD_SEALS=1033
            } else {c.b(&[0x31,0xd2,0xbe,10,4,0,0]);} // F_GET_SEALS=1034
            c.b(&[0xb8,72,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        // Typed epoll readiness helpers for Linux x86-64. ABI: open(mode);
        // ctl(epfd, op, fd, events) with a private packed 12-byte epoll_event
        // on the stack and data=fd; wait(epfd, ptr, len, timeout) with
        // maxevents=floor(len/12) and timeout in r10; pwait additionally
        // copies the checked 8-byte signal set to the stack (r8=mask, r9=8,
        // sigsetsize=8). Validation failures return -EINVAL before the
        // syscall; EINTR is never restarted (finite timeouts must not be
        // silently extended).
        "__rt_host_epoll_open"=>{
            // rdi=mode: only the fixed CLOEXEC request (mode 0) is accepted.
            c.b(&[
            0x48,0x85,0xff,0x75,0x0d,0xbf,0x00,0x00,0x08,0x00,0xb8,0x23,
            0x01,0x00,0x00,0x0f,0x05,0xc3,0x48,0xc7,0xc0,0xea,0xff,0xff,
            0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_epoll_ctl"=>{
            // rdi=epfd, rsi=op, rdx=fd, rcx=events (u32 range).
            c.b(&[
            0x48,0x85,0xff,0x78,0x52,0x48,0x81,0xff,0xff,0xff,0xff,0x7f,
            0x77,0x49,0x48,0x83,0xfe,0x01,0x7c,0x43,0x48,0x83,0xfe,0x03,
            0x7f,0x3d,0x48,0x85,0xd2,0x78,0x38,0x48,0x81,0xfa,0xff,0xff,
            0xff,0x7f,0x77,0x2f,0x48,0x85,0xc9,0x78,0x2a,0x48,0xb8,0xff,
            0xff,0xff,0xff,0x00,0x00,0x00,0x00,0x48,0x39,0xc1,0x77,0x1b,
            0x48,0x83,0xec,0x10,0x89,0x0c,0x24,0x48,0x89,0x54,0x24,0x04,
            0x49,0x89,0xe2,0xb8,0xe9,0x00,0x00,0x00,0x0f,0x05,0x48,0x83,
            0xc4,0x10,0xc3,0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_epoll_wait"=>{
            // rdi=epfd, rsi=caller buffer, rdx=capacity, rcx=timeout
            // (-1 or 0..INT_MAX). maxevents=floor(capacity/12).
            c.b(&[0x48,0x85,0xff,0x78,0x3f]); // test rdi,rdi; js bad
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f,0x77,0x36]); // cmp rdi,INT_MAX; ja bad
            c.b(&[0x48,0x83,0xfa,0x0c,0x72,0x30]); // cmp rdx,12; jb bad
            c.b(&[0x48,0x83,0xf9,0xff,0x74,0x0e]); // cmp rcx,-1; je ok
            c.b(&[0x48,0x85,0xc9,0x78,0x25]); // test rcx,rcx; js bad
            c.b(&[0x48,0x81,0xf9,0xff,0xff,0xff,0x7f,0x77,0x1c]); // cmp rcx,INT_MAX; ja bad
            c.b(&[0x48,0x89,0xd0,0x31,0xd2]); // mov rax,rdx; xor edx,edx
            c.b(&[0x41,0xb8,0x0c,0x00,0x00,0x00]); // mov r8d,12
            c.b(&[0x49,0xf7,0xf0]); // div r8 (rax=capacity/12)
            c.b(&[0x48,0x89,0xc2]); // mov rdx,rax (maxevents)
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (timeout)
            c.b(&[0xb8,0xe8,0x00,0x00,0x00,0x0f,0x05,0xc3]); // mov eax,232; syscall; ret
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_epoll_pwait"=>{
            // rdi=epfd, rsi=buffer, rdx=capacity, rcx=timeout, r8=sigset
            // pointer, r9=sigset bytes (must be exactly 8).
            c.b(&[0x48,0x85,0xff,0x78,0x5d]); // test rdi,rdi; js bad
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f,0x77,0x54]); // cmp rdi,INT_MAX; ja bad
            c.b(&[0x48,0x83,0xfa,0x0c,0x72,0x4e]); // cmp rdx,12; jb bad
            c.b(&[0x48,0x83,0xf9,0xff,0x74,0x0e]); // cmp rcx,-1; je ok
            c.b(&[0x48,0x85,0xc9,0x78,0x43]); // test rcx,rcx; js bad
            c.b(&[0x48,0x81,0xf9,0xff,0xff,0xff,0x7f,0x77,0x3a]); // cmp rcx,INT_MAX; ja bad
            c.b(&[0x49,0x83,0xf9,0x08,0x75,0x34]); // cmp r9,8; jne bad
            c.b(&[0x48,0x83,0xec,0x10]); // sub rsp,16
            c.b(&[0x49,0x8b,0x00,0x48,0x89,0x04,0x24]); // mov rax,[r8]; mov [rsp],rax
            c.b(&[0x48,0x89,0xd0,0x31,0xd2]); // mov rax,rdx; xor edx,edx
            c.b(&[0x41,0xb8,0x0c,0x00,0x00,0x00]); // mov r8d,12
            c.b(&[0x49,0xf7,0xf0]); // div r8
            c.b(&[0x48,0x89,0xc2]); // mov rdx,rax (maxevents)
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (timeout)
            c.b(&[0x49,0x89,0xe0]); // mov r8,rsp (sigmask)
            c.b(&[0x41,0xb9,0x08,0x00,0x00,0x00]); // mov r9d,8 (sigsetsize)
            c.b(&[0xb8,0x19,0x01,0x00,0x00,0x0f,0x05]); // mov eax,281; syscall
            c.b(&[0x48,0x83,0xc4,0x10,0xc3]); // add rsp,16; ret
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        // timerfd helpers: closed clocks (CLOCK_REALTIME=0, MONOTONIC=1,
        // BOOTTIME=7), fixed CLOEXEC (+NONBLOCK for mode 1), a private
        // 32-byte itimerspec built by settime (sec/nsec per half via div by
        // 1e9, old_value=NULL), and gettime with an EINTR retry that copies
        // the private record to the caller only on success (returns 32).
        "__rt_host_timerfd_create"=>{
            // rdi=clockid, rsi=mode (0=CLOEXEC, 1=CLOEXEC|NONBLOCK).
            c.b(&[0x48,0x83,0xff,0x00,0x74,0x0c]); // cmp rdi,0; je ok
            c.b(&[0x48,0x83,0xff,0x01,0x74,0x06]); // cmp rdi,1; je ok
            c.b(&[0x48,0x83,0xff,0x07,0x75,0x1f]); // cmp rdi,7; jne bad
            c.b(&[0x48,0x85,0xf6,0x74,0x0d]); // test rsi,rsi; je nb0
            c.b(&[0x48,0x83,0xfe,0x01,0x75,0x14]); // cmp rsi,1; jne bad
            c.b(&[0xbe,0x00,0x08,0x08,0x00,0xeb,0x05]); // mov esi,0x80800; jmp go
            c.b(&[0xbe,0x00,0x00,0x08,0x00]); // mov esi,0x80000 (nb0)
            c.b(&[0xb8,0x1b,0x01,0x00,0x00,0x0f,0x05,0xc3]); // mov eax,283; syscall; ret
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_timerfd_settime"=>{
            // rdi=fd, rsi=when (0 relative, 1 absolute), rdx=initial_ns,
            // rcx=interval_ns (both >= 0). Linux/glibc `struct itimerspec`
            // orders it_interval FIRST (offset 0) and it_value second
            // (offset 16); each half is split into sec/nsec via div by 1e9.
            // old_value=NULL; no EINTR restart of a state change.
            c.b(&[0x48,0x85,0xff,0x78,0x64]); // test rdi,rdi; js bad
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f,0x77,0x5b]); // cmp rdi,INT_MAX; ja bad
            c.b(&[0x48,0x85,0xf6,0x78,0x56]); // test rsi,rsi; js bad
            c.b(&[0x48,0x83,0xfe,0x01,0x77,0x50]); // cmp rsi,1; ja bad
            c.b(&[0x48,0x85,0xd2,0x78,0x4b]); // test rdx,rdx; js bad
            c.b(&[0x48,0x85,0xc9,0x78,0x46]); // test rcx,rcx; js bad
            c.b(&[0x48,0x83,0xec,0x20]); // sub rsp,32
            c.b(&[0x48,0x89,0x54,0x24,0x10]); // park initial at [rsp+16]
            c.b(&[0x48,0x89,0xc8,0x31,0xd2]); // mov rax,rcx (interval); xor edx,edx
            c.b(&[0x41,0xb8,0x00,0xca,0x9a,0x3b]); // mov r8d,1000000000
            c.b(&[0x49,0xf7,0xf0]); // div r8
            c.b(&[0x48,0x89,0x04,0x24,0x48,0x89,0x54,0x24,0x08]); // it_interval sec/nsec
            c.b(&[0x48,0x8b,0x44,0x24,0x10,0x31,0xd2]); // rax=initial; xor edx,edx
            c.b(&[0x49,0xf7,0xf0]); // div r8
            c.b(&[0x48,0x89,0x44,0x24,0x10,0x48,0x89,0x54,0x24,0x18]); // it_value sec/nsec
            c.b(&[0x48,0x89,0xe2]); // mov rdx,rsp (itimerspec*)
            c.b(&[0x4d,0x31,0xd2]); // xor r10,r10 (old_value=NULL)
            c.b(&[0xb8,0x1e,0x01,0x00,0x00,0x0f,0x05]); // mov eax,286; syscall
            c.b(&[0x48,0x83,0xc4,0x20,0xc3]); // add rsp,32; ret
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_timerfd_gettime"=>{
            // rdi=fd, rsi=caller buffer, rdx=capacity (>=32). Private 32-byte
            // record; EINTR retries (idempotent read); caller sees bytes only
            // on success; returns 32.
            c.b(&[0x48,0x85,0xff,0x78,0x57]); // test rdi,rdi; js bad
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f,0x77,0x4e]); // cmp rdi,INT_MAX; ja bad
            c.b(&[0x48,0x83,0xfa,0x20,0x72,0x48]); // cmp rdx,32; jb bad
            c.b(&[0x49,0x89,0xf2]); // mov r10,rsi (save caller buffer)
            c.b(&[0x48,0x83,0xec,0x20]); // sub rsp,32
            c.b(&[0x48,0x89,0xe6]); // mov rsi,rsp
            c.b(&[0xb8,0x1f,0x01,0x00,0x00,0x0f,0x05]); // mov eax,287; syscall
            c.b(&[0x48,0x83,0xf8,0xfc,0x74,0xf0]); // cmp rax,-4; je retry
            c.b(&[0x48,0x85,0xc0,0x78,0x27]); // test rax,rax; js done
            c.b(&[0x48,0x8b,0x14,0x24,0x49,0x89,0x12]); // copy qword 0
            c.b(&[0x48,0x8b,0x54,0x24,0x08,0x49,0x89,0x52,0x08]); // copy qword 8
            c.b(&[0x48,0x8b,0x54,0x24,0x10,0x49,0x89,0x52,0x10]); // copy qword 16
            c.b(&[0x48,0x8b,0x54,0x24,0x18,0x49,0x89,0x52,0x18]); // copy qword 24
            c.b(&[0xb8,0x20,0x00,0x00,0x00]); // mov eax,32
            c.b(&[0x48,0x83,0xc4,0x20,0xc3]); // add rsp,32; ret
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // mov rax,-22; ret
        },
        "__rt_host_fallocate" => {
            // rdi=fd, rsi=closed mode bits, rdx=offset, rcx=length; the
            // kernel wants rdi/rsi/rdx and r10=length. Fail fast on any
            // bit outside {KEEP_SIZE,PUNCH_HOLE,COLLAPSE_RANGE,ZERO_RANGE,
            // INSERT_RANGE} (mask59) and on negative bounds before the
            // single raw syscall; the wrapper already rejected invalid
            // flag combinations and zero length locally. No EINTR retry:
            // allocation may change file size, so a partial state change
            // must be surfaced, never silently restarted.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd"); // test rdi,rdi; js
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd"); // cmp rdi,INT_MAX; ja
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"bad"); // test rsi,rsi; js (mode>=0)
            c.b(&[0x48,0xb8,0xc4,0xff,0xff,0xff,0xff,0xff,0xff,0xff,0x48,0x21,0xf0]);c.branch(&[0x0f,0x85],"bad"); // rax=~59; and rax,rsi; jnz
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad"); // test rdx,rdx; js (offset>=0)
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // test rcx,rcx; js
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (length)
            c.b(&[0xb8,0x1d,0x01,0,0,0x0f,0x05,0xc3]); // mov eax,285; syscall; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]); // -EBADF
        },
        "__rt_host_fadvise64" => {
            // rdi=fd, rsi=offset, rdx=length, rcx=closed advice 0..5.
            // The unsigned advice bound also rejects negative words. No
            // buffer access and no retry: advice is a best-effort hint
            // whose kernel errors (EINVAL/EOPNOTSUPP/EBADF) surface as-is.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"bad"); // offset>=0
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad"); // length>=0 (0 = to EOF)
            c.b(&[0x48,0x83,0xf9,0x05]);c.branch(&[0x0f,0x87],"bad"); // advice<=5 unsigned
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (advice)
            c.b(&[0xb8,0xdd,0,0,0,0x0f,0x05,0xc3]); // mov eax,221; syscall; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_sync_file_range" => {
            // rdi=fd, rsi=offset, rdx=nbytes, rcx=closed bits {1,2,4}.
            // A zero flag word and any bit outside the mask are rejected
            // before the syscall; no EINTR retry, because the kernel may
            // already have started writeback for a prefix of the range.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"bad"); // offset>=0
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad"); // nbytes>=0
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x84],"bad"); // flags!=0
            c.b(&[0x48,0xb8,0xf8,0xff,0xff,0xff,0xff,0xff,0xff,0xff,0x48,0x21,0xc8]);c.branch(&[0x0f,0x85],"bad"); // rax=~7; and rax,rcx; jnz
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (flags)
            c.b(&[0xb8,0x15,0x01,0,0,0x0f,0x05,0xc3]); // mov eax,277; syscall; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_syncfs" => {
            // rdi=fd only. syncfs(2) blocks until the filesystem of the
            // borrowed descriptor is flushed; no retry on EINTR.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0xb8,0x32,0x01,0,0,0x0f,0x05,0xc3]); // mov eax,306; syscall; ret
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_flock" => {
            // rdi=fd, rsi=LOCK_SH(1)/LOCK_EX(2)/LOCK_UN(8) plus optional
            // LOCK_NB(4); mask15. Blocking lock acquisition sleeps
            // and may return EINTR, which is surfaced without restart so
            // a cancelled wait never silently reacquires the lock.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x84],"bad"); // op!=0
            c.b(&[0x48,0xb8,0xf0,0xff,0xff,0xff,0xff,0xff,0xff,0xff,0x48,0x21,0xf0]);c.branch(&[0x0f,0x85],"bad"); // rax=~15; and rax,rsi; jnz
            c.b(&[0xb8,0x49,0,0,0,0x0f,0x05,0xc3]); // mov eax,73; syscall; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_sendfile" => {
            // rdi=fd_out, rsi=fd_in, rdx=offset, rcx=count; the kernel
            // takes rdx as a pointer to an offset word, so the caller's
            // integer offset is copied into private stack storage and the
            // kernel's offset write-back is discarded. The input position
            // is never advanced (the transfer reads through the private
            // offset only), while a seekable output position advances by
            // the number of bytes written; progress on the input side is
            // reported only through the return count. No EINTR retry;
            // short counts stay Ok(n). There is no MSG_NOSIGNAL-style
            // switch for this syscall: a broken pipe/stream destination
            // raises SIGPIPE, whose default disposition terminates the
            // process with signal 13 before any return. -EPIPE surfaces
            // whenever that terminate action does not run — SIGPIPE
            // ignored, caught by a handler that returns, or blocked on
            // the calling thread (masking is per-thread). A blocked
            // SIGPIPE is only deferred: it stays pending and is delivered
            // when the mask is relaxed, killing the process under SIG_DFL
            // even though this call already returned -EPIPE. This runtime
            // never alters process signal disposition.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd"); // fd_out>=0
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"badfd"); // fd_in>=0
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad"); // offset>=0
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // count>=0
            c.b(&[0x48,0x83,0xec,0x10]); // sub rsp,16
            c.b(&[0x48,0x89,0x14,0x24]); // mov [rsp],rdx (private offset)
            c.b(&[0x48,0x89,0xe2]); // mov rdx,rsp
            c.b(&[0x49,0x89,0xca]); // mov r10,rcx (count)
            c.b(&[0xb8,0x28,0,0,0,0x0f,0x05]); // mov eax,40; syscall
            c.b(&[0x48,0x83,0xc4,0x10,0xc3]); // add rsp,16; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_copy_file_range" => {
            // rdi=fd_in, rsi=offset_in, rdx=fd_out, rcx=offset_out,
            // r8=count; kernel ABI is rdi, rsi=&offset_in, rdx=fd_out,
            // r10=&offset_out, r8=count, r9=flags(0). Both offset words
            // live in private stack storage — the caller never supplies
            // an address — and the kernel's write-back is discarded:
            // progress is the returned count only, and neither file
            // position advances. No EINTR retry; short counts stay Ok(n).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd"); // fd_in>=0
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"bad"); // offset_in>=0
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"badfd"); // fd_out>=0
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // offset_out>=0
            c.b(&[0x4d,0x85,0xc0]);c.branch(&[0x0f,0x88],"bad"); // test r8,r8; js (count>=0)
            c.b(&[0x48,0x83,0xec,0x10]); // sub rsp,16
            c.b(&[0x48,0x89,0x34,0x24]); // mov [rsp],rsi (offset_in)
            c.b(&[0x48,0x89,0x4c,0x24,8]); // mov [rsp+8],rcx (offset_out)
            c.b(&[0x48,0x89,0xe6]); // mov rsi,rsp
            c.b(&[0x4c,0x8d,0x54,0x24,8]); // lea r10,[rsp+8]
            c.b(&[0x4d,0x31,0xc9]); // xor r9,r9 (flags=0)
            c.b(&[0xb8,0x46,0x01,0,0,0x0f,0x05]); // mov eax,326; syscall
            c.b(&[0x48,0x83,0xc4,0x10,0xc3]); // add rsp,16; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_clock_getres" => {
            // rdi=clock id (closed set0/1/7), rsi=caller bytes,
            // rdx=capacity (>=16). Same private-staging discipline as
            // __rt_host_clock_read: EINTR retries (a side-effect-free
            // query), exactly16 bytes reach the caller only on success,
            // and error returns never publish stack bytes.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,7]);c.branch(&[0x0f,0x85],"invalid");
            c.label("valid_id");c.b(&[0x48,0x83,0xfa,16]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x56,0x48,0x83,0xec,16,0x48,0x89,0xe6]); // push rsi; sub rsp,16; rsi=rsp
            c.label("clock");c.b(&[0xb8,229,0,0,0,0x0f,0x05]); // mov eax,229; syscall
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"clock"); // EINTR retry
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"done"); // error: rax=-errno
            c.b(&[0x48,0x8b,0x54,0x24,16,0x48,0x8b,0x04,0x24,0x48,0x89,0x02]); // copy qword0 to caller
            c.b(&[0x48,0x8b,0x44,0x24,8,0x48,0x89,0x42,8,0xb8,16,0,0,0]); // copy qword8; eax=16
            c.label("done");c.b(&[0x48,0x83,0xc4,24,0xc3]); // add rsp,24; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -22
        },
        "__rt_host_clock_nanosleep" => {
            // rdi=clock id (closed set0/1/7), rsi=relative nanoseconds
            // >=0. A private timespec is built on the stack (sec=ns/1e9,
            // nsec=ns%1e9), flags=0 (relative only), rmtp=NULL: no
            // absolute TIMER_ABSTIME mode and no remaining-time output
            // are exposed. EINTR is returned without restart, so a
            // finite sleep is never silently re-entered.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x84],"valid_id");
            c.b(&[0x48,0x83,0xff,7]);c.branch(&[0x0f,0x85],"invalid");
            c.label("valid_id");c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // ns>=0
            c.b(&[0x48,0x83,0xec,16]); // sub rsp,16
            c.b(&[0x48,0x89,0xf0,0x31,0xd2]); // mov rax,rsi; xor edx,edx
            c.b(&[0x41,0xb8,0x00,0xca,0x9a,0x3b]); // mov r8d,1000000000
            c.b(&[0x49,0xf7,0xf0]); // div r8 → rax=sec, rdx=nsec
            c.b(&[0x48,0x89,0x04,0x24,0x48,0x89,0x54,0x24,8]); // [rsp]=sec; [rsp+8]=nsec
            c.b(&[0x48,0x89,0xe2]); // mov rdx,rsp (rqtp*)
            c.b(&[0x31,0xf6]); // xor esi,esi (flags=0, relative)
            c.b(&[0x4d,0x31,0xd2]); // xor r10,r10 (rmtp=NULL)
            c.b(&[0xb8,0xe6,0,0,0,0x0f,0x05]); // mov eax,230; syscall
            c.b(&[0x48,0x83,0xc4,16,0xc3]); // add rsp,16; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -22
        },
        "__rt_host_nanosleep" => {
            // rdi=relative nanoseconds >=0. Private timespec built on the
            // stack (sec=ns/1e9, nsec=ns%1e9), rem=NULL. EINTR surfaces
            // without restart (same contract as clock_nanosleep);
            c.b(&[72,133,255]); // test   rdi,rdi
            c.branch(&[0x0f,0x88],"invalid"); // js     46 <invalid>
            c.b(&[72,131,236,16]); // sub    rsp,0x10
            c.b(&[72,137,248]); // mov    rax,rdi
            c.b(&[49,210]); // xor    edx,edx
            c.b(&[65,184,0,202,154,59]); // mov    r8d,0x3b9aca00
            c.b(&[73,247,240]); // div    r8
            c.b(&[72,137,4,36]); // mov    QWORD PTR [rsp],rax
            c.b(&[72,137,84,36,8]); // mov    QWORD PTR [rsp+0x8],rdx
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[49,246]); // xor    esi,esi
            c.b(&[184,35,0,0,0]); // mov    eax,0x23
            c.b(&[15,5]); // syscall
            c.b(&[72,131,196,16]); // add    rsp,0x10
            c.b(&[72,133,192]); // test   rax,rax
            c.branch(&[0x0f,0x89],"done"); // jns    45 <done>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8d],"done"); // jge    45 <done>
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.label("done");
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_membarrier" => {
            // rdi=closed command 0..=10 (facade enum). flags pinned to 0.
            // QUERY masks pass verbatim; negative results in the errno
            // interval pass through, anything else normalizes to -EIO.
            c.b(&[72,131,255,10]); // cmp    rdi,0xa
            c.branch(&[0x0f,0x87],"invalid"); // ja     24 <invalid>
            c.b(&[49,246]); // xor    esi,esi
            c.b(&[184,68,1,0,0]); // mov    eax,0x144
            c.b(&[15,5]); // syscall
            c.b(&[72,133,192]); // test   rax,rax
            c.branch(&[0x0f,0x89],"done"); // jns    23 <done>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8d],"done"); // jge    23 <done>
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.label("done");
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_epoll_pwait2" => {
            // rdi=epfd, rsi=caller buffer, rdx=capacity (>=12),
            // rcx=timeout_ns (-1 = infinite or >=0; no INT_MAX cap —
            // nanosecond timeouts use the full non-negative range),
            // r8=8-byte sigset pointer, r9=sigset bytes (exactly8).
            // Finite timeouts materialize a private timespec; -1 passes
            // NULL. maxevents=floor(capacity/12). ENOSYS (-38) from a
            // kernel older than 5.11 surfaces untouched — no fallback.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"bad"); // test rdi,rdi; js
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"bad"); // cmp rdi,INT_MAX; ja
            c.b(&[0x48,0x83,0xfa,0x0c]);c.branch(&[0x0f,0x82],"bad"); // cmp rdx,12; jb
            c.b(&[0x49,0x83,0xf9,0x08]);c.branch(&[0x0f,0x85],"bad"); // cmp r9,8; jne
            c.b(&[0x48,0x83,0xf9,0xff]);c.branch(&[0x0f,0x84],"infinite"); // cmp rcx,-1; je
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // test rcx,rcx; js (rcx<-1)
            // Finite timeout: private [sigset][timespec] on the stack.
            c.b(&[0x48,0x83,0xec,0x18]); // sub rsp,24
            c.b(&[0x49,0x8b,0x00,0x48,0x89,0x04,0x24]); // mov rax,[r8]; mov [rsp],rax (sigset copy)
            c.b(&[0x48,0x89,0xd0,0x31,0xd2]); // mov rax,rdx; xor edx,edx (consume capacity)
            c.b(&[0x41,0xbb,0x0c,0,0,0]); // mov r11d,12
            c.b(&[0x49,0xf7,0xf3]); // div r11 → rax=maxevents
            c.b(&[0x49,0x89,0xc3]); // mov r11,rax (save maxevents)
            c.b(&[0x48,0x89,0xc8,0x31,0xd2]); // mov rax,rcx; xor edx,edx
            c.b(&[0x41,0xb9,0x00,0xca,0x9a,0x3b]); // mov r9d,1000000000
            c.b(&[0x49,0xf7,0xf1]); // div r9 → rax=sec, rdx=nsec
            c.b(&[0x48,0x89,0x44,0x24,8,0x48,0x89,0x54,0x24,16]); // [rsp+8]=sec; [rsp+16]=nsec
            c.b(&[0x4c,0x8d,0x54,0x24,8]); // lea r10,[rsp+8] (timeout*)
            c.b(&[0x4c,0x89,0xda]); // mov rdx,r11 (maxevents)
            c.b(&[0x49,0x89,0xe0]); // mov r8,rsp (sigmask)
            c.b(&[0x41,0xb9,0x08,0,0,0]); // mov r9d,8 (sigsetsize)
            c.b(&[0xb8,0xb9,0x01,0,0,0x0f,0x05]); // mov eax,441; syscall
            c.b(&[0x48,0x83,0xc4,0x18,0xc3]); // add rsp,24; ret
            c.label("infinite");
            c.b(&[0x48,0x89,0xd0,0x31,0xd2]); // mov rax,rdx; xor edx,edx
            c.b(&[0x41,0xbb,0x0c,0,0,0]); // mov r11d,12
            c.b(&[0x49,0xf7,0xf3]); // div r11
            c.b(&[0x48,0x89,0xc2]); // mov rdx,rax (maxevents)
            c.b(&[0x4d,0x31,0xd2]); // xor r10,r10 (NULL timeout)
            c.b(&[0x41,0xb9,0x08,0,0,0]); // mov r9d,8 (sigsetsize)
            c.b(&[0xb8,0xb9,0x01,0,0,0x0f,0x05,0xc3]); // mov eax,441; syscall; ret
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -22
        },
        "__rt_host_getrandom" => {
            // The host call convention delivers rdi=closed flag bits
            // (1=GRND_NONBLOCK, 2=GRND_RANDOM, 4=GRND_INSECURE), rsi=caller
            // buffer, rdx=capacity; the kernel syscall ABI is the opposite
            // order: rdi=buf, rsi=count, rdx=flags. Shuffle first, then
            // validate the flag word before the single raw syscall: the
            // kernel rejects unknown GRND bits and the RANDOM|INSECURE
            // conflict with EINVAL on its own, so this closed-set check is
            // fail-fast defense that keeps invalid words out of the syscall
            // entirely; the count bound keeps the count argument inside the
            // kernel's signed-count contract without any restart path.
            c.b(&[0x48,0x89,0xd0,0x48,0x89,0xfa,0x48,0x89,0xf7,0x48,0x89,0xc6]); // rax=cap; rdx=flags; rdi=buf; rsi=cap
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid"); // test rdx,rdx; js
            c.b(&[0x48,0x81,0xfa,7,0,0,0]);c.branch(&[0x0f,0x87],"invalid"); // flags<=7
            c.b(&[0x48,0x89,0xd0,0x83,0xe0,6,0x83,0xf8,6]);c.branch(&[0x0f,0x84],"invalid"); // RANDOM|INSECURE rejected
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // count<=INT_MAX (unsigned)
            c.b(&[0xb8,0x3e,0x01,0,0,0x0f,0x05,0xc3]); // mov eax,318; syscall; ret
            // Local rejection above returns -EINVAL before the syscall, so
            // the caller's buffer cannot have been touched. After the buffer
            // is handed to the kernel, error returns assume a conforming
            // kernel and memory with no trace/seccomp layer subverting the
            // result: EINTR/ENOSYS/EINVAL complete before any copy, and
            // EFAULT is unreachable through validated slices.
            // EINTR is surfaced, never restarted, rather than silently
            // extending a blocking entropy wait.
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_getcpu"=>{
            // rdi=caller buffer, rsi=capacity (>=8). getcpu(&cpu,&node,NULL):
            // tcache is always NULL (no user caching). Private staging is
            // preset to an all-ones sentinel on every attempt (incl. EINTR
            // retries); success requires rax==0 AND neither staging word
            // still sentinel, so a fabricated no-write success cannot copy
            // stale bytes. Errors are the full [-4095,-1] interval, anything
            // else nonzero is -EIO; the caller buffer is untouched on error.
            c.b(&[72,131,254,8]);
            c.branch(&[15,130],"bad");
            c.b(&[73,137,248,72,131,236,8]);
            c.label("retry");
            c.b(&[72,199,4,36,255,255,255,255,72,137,231,72,141,116,36,4,49,210,184,53,1,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[139,4,36,131,248,255]);
            c.branch(&[15,132],"eio");
            c.b(&[139,68,36,4,131,248,255]);
            c.branch(&[15,132],"eio");
            c.b(&[72,139,4,36,73,137,0,49,192]);
            c.branch(&[233],"done");
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255]);
            c.label("done");
            c.b(&[72,131,196,8,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sysinfo"=>{
            // rdi=caller buffer, rsi=capacity (>=112). sysinfo fills a private
            // 112-byte staging that is ZEROED on every attempt (incl. EINTR
            // retries), so a fabricated no-write success publishes defined
            // zeros (which the facade then rejects: mem_unit/total_ram are
            // never zero on a real kernel), never stale stack. Success iff
            // rax==0; errno interval [-4095,-1] passes through; else -EIO.
            // Copied to the caller only on success.
            c.b(&[72,131,254,112]);
            c.branch(&[15,130],"bad");
            c.b(&[73,137,248,72,131,236,112]);
            c.label("retry");
            c.b(&[49,201]);
            c.label("zloop");
            c.b(&[72,199,4,12,0,0,0,0,72,131,193,8,72,131,249,112]);
            c.branch(&[15,130],"zloop");
            c.b(&[72,137,231,184,99,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[49,201]);
            c.label("cloop");
            c.b(&[72,139,4,12,73,137,4,8,72,131,193,8,72,131,249,112]);
            c.branch(&[15,130],"cloop");
            c.b(&[49,192]);
            c.label("done");
            c.b(&[72,131,196,112,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_times"=>{
            // rdi=caller buffer, rsi=capacity (>=32). times(&tms) writes four
            // clock_t (32 bytes); the return is elapsed ticks. Private staging
            // is zeroed on every attempt. Errors are exactly rax in
            // [-4095,-1] (returned WITHOUT copying); a negative return
            // outside that interval is -EIO; otherwise rax is the elapsed
            // count and the record is copied. EINTR retries.
            c.b(&[72,131,254,32]);
            c.branch(&[15,130],"bad");
            c.b(&[73,137,248,72,131,236,32]);
            c.label("retry");
            c.b(&[72,199,4,36,0,0,0,0,72,199,68,36,8,0,0,0,0,72,199,68,36,16,0,0,0,0,72,199,68,36,24,0,0,0,0,72,137,231,184,100,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,133,192]);
            c.branch(&[15,136],"eio");
            c.b(&[73,137,193,72,139,20,36,73,137,16,72,139,84,36,8,73,137,80,8,72,139,84,36,16,73,137,80,16,72,139,84,36,24,73,137,80,24,76,137,200]);
            c.branch(&[233],"done");
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255]);
            c.label("done");
            c.b(&[72,131,196,32,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_getpriority"=>{
            // rdi=which (0=PROCESS,1=PGRP,2=USER), rsi=who (0..INT_MAX, full
            // i64 validated before the syscall: no 64->32 truncation). Raw
            // success is 20-nice in [1,40]; errno interval [-4095,-1] passes
            // through verbatim; any other value (0, >40, negative non-errno)
            // is -EIO. EINTR retries.
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,131,255,2]);
            c.branch(&[15,135],"bad");
            c.b(&[72,133,246]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,254,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.label("retry");
            c.b(&[184,140,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,131,248,1]);
            c.branch(&[15,130],"eio");
            c.b(&[72,131,248,40]);
            c.branch(&[15,135],"eio");
            c.b(&[195]);
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255,195]);
            c.label("done");
            c.b(&[195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_ioprio_get"=>{
            // rdi=which (1=PROCESS,2=PGRP,3=USER), rsi=who (0..INT_MAX
            // validated on the full i64). Kernel returns the packed ioprio
            // (class bits 13..15, hint bits 3..12, level bits 0..2). Valid
            // successes: raw==0 (IOPRIO_CLASS_NONE, unset PROCESS target or
            // aggregate with nothing set), or class 1..3 with the hint zero
            // unless class==Idle(3). Bits above 15, classes 4..7, NONE with
            // nonzero data, and nonzero hint for non-Idle classes are -EIO.
            // Errno interval [-4095,-1] passes through. EINTR retries.
            c.b(&[72,131,255,1]);
            c.branch(&[15,130],"bad");
            c.b(&[72,131,255,3]);
            c.branch(&[15,135],"bad");
            c.b(&[72,133,246]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,254,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.label("retry");
            c.b(&[184,252,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,133,192]);
            c.branch(&[15,136],"eio");
            c.b(&[72,61,255,255,0,0]);
            c.branch(&[15,135],"eio");
            c.b(&[72,137,194,72,193,234,13,72,131,226,7,72,131,250,3]);
            c.branch(&[15,135],"eio");
            c.b(&[72,133,210]);
            c.branch(&[15,133],"hintcheck");
            c.b(&[72,133,192]);
            c.branch(&[15,133],"eio");
            c.b(&[195]);
            c.label("hintcheck");
            c.b(&[72,137,193,72,193,233,3,72,129,225,255,3,0,0,72,133,201]);
            c.branch(&[15,132],"done");
            c.b(&[72,131,250,3]);
            c.branch(&[15,133],"eio");
            c.b(&[195]);
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255,195]);
            c.label("done");
            c.b(&[195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_getscheduler"=>{
            // rdi=pid (0..INT_MAX, full i64). Kernel returns policy (bits
            // 0..2) ORed with SCHED_RESET_ON_FORK (0x40000000). The full
            // word is validated: any bit outside 0x40000007, or a policy
            // code outside {0,1,2,3,5,6}, is -EIO (masking alone is not
            // validation: raw 65536 must not decode as policy 0). Errno
            // interval [-4095,-1] passes through. EINTR retries.
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,255,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.label("retry");
            c.b(&[184,145,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,137,193,72,129,225,248,255,255,191,72,133,201]);
            c.branch(&[15,133],"eio");
            c.b(&[72,137,193,72,131,225,7,72,131,249,6]);
            c.branch(&[15,135],"eio");
            c.b(&[72,131,249,4]);
            c.branch(&[15,132],"eio");
            c.b(&[195]);
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255,195]);
            c.label("done");
            c.b(&[195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_get_priority_min"=>{
            // rdi=policy in {0,1,2,3,5,6} (else -EINVAL before syscall).
            // Static kernel bound; errno interval [-4095,-1] passes through,
            // negative non-errno is -EIO. EINTR retries.
            c.b(&[72,131,255,6]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,255,4]);
            c.branch(&[15,132],"bad");
            c.label("retry");
            c.b(&[184,147,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,133,192]);
            c.branch(&[15,136],"eio");
            c.b(&[195]);
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255,195]);
            c.label("done");
            c.b(&[195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_get_priority_max"=>{
            // rdi=policy in {0,1,2,3,5,6} (else -EINVAL before syscall).
            // Static kernel bound; errno interval [-4095,-1] passes through,
            // negative non-errno is -EIO. EINTR retries.
            c.b(&[72,131,255,6]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,255,4]);
            c.branch(&[15,132],"bad");
            c.label("retry");
            c.b(&[184,146,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,133,192]);
            c.branch(&[15,136],"eio");
            c.b(&[195]);
            c.label("eio");
            c.b(&[72,199,192,251,255,255,255,195]);
            c.label("done");
            c.b(&[195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_getparam"=>{
            // rdi=pid, rsi=caller buffer, rdx=capacity (>=8: the helper
            // stages and copies a full qword; the kernel writes only the
            // 4-byte priority). Private staging is zeroed on every attempt;
            // copied only on rax==0 success. Errno interval passes through,
            // other nonzero is -EIO. EINTR retries. pid parked on stack,
            // destination in r14 (push/pop).
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,255,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,250,8]);
            c.branch(&[15,130],"bad");
            c.b(&[65,86,73,137,246,72,131,236,16,72,137,60,36]);
            c.label("retry");
            c.b(&[72,199,68,36,8,0,0,0,0,72,139,60,36,72,141,116,36,8,184,143,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[72,139,68,36,8,73,137,6,49,192]);
            c.label("done");
            c.b(&[72,131,196,16,65,94,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_rr_get_interval"=>{
            // rdi=pid, rsi=caller buffer, rdx=capacity (>=16). Private
            // 16-byte timespec staging zeroed on every attempt; copied only
            // on rax==0 success. Errno interval passes through, other
            // nonzero is -EIO. EINTR retries. pid parked, dest in r14.
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,255,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,250,16]);
            c.branch(&[15,130],"bad");
            c.b(&[65,86,73,137,246,72,131,236,24,72,137,60,36]);
            c.label("retry");
            c.b(&[72,199,68,36,8,0,0,0,0,72,199,68,36,16,0,0,0,0,72,139,60,36,72,141,116,36,8,184,148,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[72,139,68,36,8,73,137,6,72,139,68,36,16,73,137,70,8,49,192]);
            c.branch(&[233],"done");
            c.label("done");
            c.b(&[72,131,196,24,65,94,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_sched_getattr"=>{
            // rdi=pid, rsi=caller buffer, rdx=capacity (>=56). Private
            // 56-byte sched_attr staging ZEROED on every attempt (incl.
            // EINTR retries) — deliberately no size=56 preset in the
            // buffer: the syscall size argument (rdx=56) is separate, and
            // the kernel writes the reported size into bytes 0..4 on
            // success, so a fabricated no-write success leaves size==0 for
            // the facade to reject. Copied only on rax==0 success; errno
            // interval passes through, other nonzero is -EIO. pid parked
            // on stack, destination in r14 (push/pop).
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,255,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,250,56]);
            c.branch(&[15,130],"bad");
            c.b(&[65,86,73,137,246,72,131,236,64,72,137,124,36,56]);
            c.label("retry");
            c.b(&[49,201]);
            c.label("zloop");
            c.b(&[72,199,4,12,0,0,0,0,72,131,193,8,72,131,249,56]);
            c.branch(&[15,130],"zloop");
            c.b(&[72,139,124,36,56,72,137,230,186,56,0,0,0,69,49,210,184,59,1,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[49,201]);
            c.label("cloop");
            c.b(&[72,139,4,12,73,137,4,14,72,131,193,8,72,131,249,56]);
            c.branch(&[15,130],"cloop");
            c.b(&[49,192]);
            c.label("done");
            c.b(&[72,131,196,64,65,94,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_capget"=>{
            // rdi=pid, rsi=caller buffer, rdx=capacity (>=32). Private
            // 32-byte staging: header {version=0x20080522 (V3), pid} + two
            // data words ZEROED on every attempt. Copied only on rax==0
            // success; errno interval passes through, other nonzero -EIO.
            // EINTR retries. pid parked (dword), dest in r14.
            c.b(&[72,133,255]);
            c.branch(&[15,136],"bad");
            c.b(&[72,129,255,255,255,255,127]);
            c.branch(&[15,135],"bad");
            c.b(&[72,131,250,32]);
            c.branch(&[15,130],"bad");
            c.b(&[65,86,73,137,246,72,131,236,40,137,124,36,32]);
            c.label("retry");
            c.b(&[199,4,36,34,5,8,32,139,124,36,32,137,124,36,4,72,199,68,36,8,0,0,0,0,72,199,68,36,16,0,0,0,0,72,199,68,36,24,0,0,0,0,72,137,231,72,141,116,36,8,184,125,0,0,0,15,5,72,131,248,252]);
            c.branch(&[15,132],"retry");
            c.b(&[72,133,192]);
            c.branch(&[15,132],"got");
            c.b(&[72,137,193,72,129,193,255,15,0,0,72,129,249,254,15,0,0]);
            c.branch(&[15,134],"done");
            c.b(&[72,199,192,251,255,255,255]);
            c.branch(&[233],"done");
            c.label("got");
            c.b(&[72,139,4,36,73,137,6,72,139,68,36,8,73,137,70,8,72,139,68,36,16,73,137,70,16,72,139,68,36,24,73,137,70,24,49,192]);
            c.label("done");
            c.b(&[72,131,196,40,65,94,195]);
            c.label("bad");
            c.b(&[72,199,192,234,255,255,255,195]);
        },
        "__rt_host_identity" => {
            // rdi = closed kind word:0 uid,1 euid,2 gid,3 egid,4 ppid,
            //5 tid,6 pgrp. Every member is a no-argument identity query
            // the kernel always answers; the kind word has no kernel
            // counterpart, so it is range-checked locally and an unknown
            // kind returns -EINVAL before any syscall.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x85],"k1"); // cmp rdi,0; jne
            c.b(&[0xb8,102,0,0,0,0x0f,0x05,0xc3]); // getuid
            c.label("k1");
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x85],"k2");
            c.b(&[0xb8,107,0,0,0,0x0f,0x05,0xc3]); // geteuid
            c.label("k2");
            c.b(&[0x48,0x83,0xff,2]);c.branch(&[0x0f,0x85],"k3");
            c.b(&[0xb8,104,0,0,0,0x0f,0x05,0xc3]); // getgid
            c.label("k3");
            c.b(&[0x48,0x83,0xff,3]);c.branch(&[0x0f,0x85],"k4");
            c.b(&[0xb8,108,0,0,0,0x0f,0x05,0xc3]); // getegid
            c.label("k4");
            c.b(&[0x48,0x83,0xff,4]);c.branch(&[0x0f,0x85],"k5");
            c.b(&[0xb8,110,0,0,0,0x0f,0x05,0xc3]); // getppid
            c.label("k5");
            c.b(&[0x48,0x83,0xff,5]);c.branch(&[0x0f,0x85],"k6");
            c.b(&[0xb8,186,0,0,0,0x0f,0x05,0xc3]); // gettid
            c.label("k6");
            c.b(&[0x48,0x83,0xff,6]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xb8,111,0,0,0,0x0f,0x05,0xc3]); // getpgrp
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_session_query" => {
            // rdi = kind (0 getpgid,1 getsid), rsi = pid; both words
            // are validated locally before any syscall: kind must be0
            // or1 (121 +3*kind selects121 getpgid /124 getsid) and pid
            // must lie in the full range0..=INT_MAX. pid_t is a signed
            // 32-bit value, so the kernel silently truncates anything
            // outside that window on BOTH signs: a wide positive (2^32)
            // truncates to0 = self, a wide negative (-2^32) also
            // truncates to0 = self and -2^32+live_pid resolves that
            // live pid, and an in-range negative such as -1 resolves
            // nothing (kernel ESRCH, not EINVAL). Every out-of-window
            // value is therefore rejected here with -EINVAL and no
            // syscall: this source-callable helper has no negative-pid
            // contract at all.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x87],"invalid"); // kind<=1
            c.b(&[0x48,0x83,0xfe,0]);c.branch(&[0x0f,0x8c],"invalid"); // pid>=0 (signed)
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x8f],"invalid"); // pid<=INT_MAX
            c.b(&[0x69,0xc7,3,0,0,0]); // imul eax,edi,3
            c.b(&[0x83,0xc0,121]); // eax =121 +3*kind
            c.b(&[0x48,0x89,0xf7]); // rdi = pid
            c.b(&[0x0f,0x05,0xc3]); // syscall; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_setpgid" => {
            // rdi = pid (0 = calling process), rsi = pgid. Both words are
            // closed to [0, INT_MAX] before setpgid(109): pid_t truncation
            // is rejected locally, exactly like session_query. EPERM/ESRCH
            // and every other kernel error surface unchanged; no EINTR
            // restart (the call is not interruptible once entered).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid"); // pid >=0
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // pid<=INT_MAX
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // pgid>=0
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // pgid<=INT_MAX
            c.b(&[0xb8,109,0,0,0,0x0f,0x05,0xc3]); // setpgid; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_setsid" => {
            // setsid(112): no arguments, no local rejects. Returns the new
            // session id (>=0) or -errno; EPERM when the caller already is
            // a process-group leader surfaces as-is. Not interruptible.
            c.b(&[0xb8,112,0,0,0,0x0f,0x05,0xc3]); // setsid; ret
        },
        "__rt_host_setpriority" => {
            // rdi = which (0 process /1 pgrp /2 user), rsi = who, rdx =
            // nice in [-20,19]. The closed domains precede the syscall so
            // the kernel never sees a truncated who or a wild nice.
            c.b(&[0x48,0x83,0xff,2]);c.branch(&[0x0f,0x87],"invalid"); // which<=2
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // who>=0
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // who<=INT_MAX
            c.b(&[0x48,0x83,0xfa,0xec]);c.branch(&[0x0f,0x8c],"invalid"); // prio>=-20
            c.b(&[0x48,0x83,0xfa,19]);c.branch(&[0x0f,0x8f],"invalid"); // prio<=19
            c.b(&[0xb8,141,0,0,0,0x0f,0x05,0xc3]); // setpriority; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_setrlimit" => {
            // rdi = resource (0..15), rsi = cur, rdx = max. The two limit
            // words pass through as raw rlim_t bit patterns (a -1 is
            // RLIM_INFINITY), so no sign rewriting happens here; the
            // kernel enforces cur<=max and the resource domain is closed
            // before setrlimit(160) reads the private stack record.
            c.b(&[0x48,0x81,0xff,15,0,0,0]);c.branch(&[0x0f,0x87],"invalid"); // resource<=15
            c.b(&[0x48,0x83,0xec,16]); // sub rsp,16 (struct rlimit)
            c.b(&[0x48,0x89,0x34,0x24]); // [rsp] = cur
            c.b(&[0x48,0x89,0x54,0x24,8]); // [rsp+8] = max
            c.b(&[0x48,0x89,0xe6]); // rsi = &rlim (the syscall wants the record pointer, not the raw soft word)
            c.b(&[0xb8,160,0,0,0,0x0f,0x05]); // setrlimit(resource, &rlim)
            c.b(&[0x48,0x83,0xc4,16,0xc3]); // add rsp,16; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_readahead" => {
            // rdi = fd, rsi = offset (>=0), rdx = count (>=0). The file
            // position is never consulted or moved by readahead(187); a
            // negative word would wrap into a huge size_t, so both ranges
            // are rejected locally. The call schedules read-ahead and
            // returns without transferring bytes; EINTR surfaces as-is.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid"); // fd>=0
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // fd<=INT_MAX
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // offset>=0
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid"); // count>=0
            c.b(&[0xb8,187,0,0,0,0x0f,0x05,0xc3]); // readahead; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_pidfd_getfd" => {
            // rdi = pidfd, rsi = target_fd, flags hard-wired to 0.
            // pidfd_getfd(438) needs PTRACE_MODE_READ_REALCREDS against
            // the target: EPERM surfaces unchanged and no descriptor is
            // created. Both words are closed to [0, INT_MAX] first.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x31,0xd2]); // rdx = flags0
            c.b(&[0xb8,0xb6,1,0,0,0x0f,0x05,0xc3]); // pidfd_getfd(438); ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_utime" => {
            // rdi = path ptr, rsi = path len, rdx = atime sec, rcx = mtime
            // sec. A private16-byte utimbuf (two i64 seconds) lives on the
            // stack next to the NUL-terminated path copy; utime(132) only
            // reads both. EINTR restarts like chmod/open (the retry is
            // unobservable for a whole-second timestamp set).
            c.b(&[0x49,0x89,0xc8]); // mov r8, rcx (mtime sec survives the copy)
            c.b(&[0x48,0x81,0xec,0x18,0x10,0,0]); // sub rsp,4120 (path4104 + utimbuf16)
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // len<=4095
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid"); // interior NUL
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]); // NUL terminate
            c.b(&[0x48,0x89,0x94,0x24,0x08,0x10,0,0]); // [rsp+0x1008] = atime (rdx)
            c.b(&[0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // [rsp+0x1010] = mtime (r8)
            c.b(&[0x48,0x89,0xe7]); // rdi = path
            c.b(&[0x48,0x8d,0xb4,0x24,0x08,0x10,0,0]); // rsi = &utimbuf
            c.label("retry");c.b(&[0xb8,132,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry"); // EINTR restart
            c.b(&[0x48,0x81,0xc4,0x18,0x10,0,0,0xc3]); // add rsp,4120; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x18,0x10,0,0,0xc3]);
        },
        "__rt_host_utimes" => {
            // rdi = path ptr, rsi = path len, rdx/rcx = atime sec/usec,
            // r8/r9 = mtime sec/usec. A private32-byte timeval[2] record
            // (four i64 words) is built next to the path copy; utimes(235)
            // only reads it. EINTR restarts like open/chmod.
            c.b(&[0x49,0x89,0xca]); // mov r10, rcx (a_usec survives the copy)
            c.b(&[0x48,0x81,0xec,0x28,0x10,0,0]); // sub rsp,4136 (path4104 + timeval32)
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]);
            c.b(&[0x48,0x89,0x94,0x24,0x08,0x10,0,0]); // [0x1008] a_sec (rdx)
            c.b(&[0x4c,0x89,0x94,0x24,0x10,0x10,0,0]); // [0x1010] a_usec (r10)
            c.b(&[0x4c,0x89,0x84,0x24,0x18,0x10,0,0]); // [0x1018] m_sec (r8)
            c.b(&[0x4c,0x89,0x8c,0x24,0x20,0x10,0,0]); // [0x1020] m_usec (r9)
            c.b(&[0x48,0x89,0xe7]); // rdi = path
            c.b(&[0x48,0x8d,0xb4,0x24,0x08,0x10,0,0]); // rsi = &timeval[0]
            c.label("retry");c.b(&[0xb8,235,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry");
            c.b(&[0x48,0x81,0xc4,0x28,0x10,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x28,0x10,0,0,0xc3]);
        },
        "__rt_host_futimesat" => {
            // rdi = dirfd (-100 AT_FDCWD or [0,INT_MAX]), rsi/rdx = path
            // view, rcx/r8 = atime sec/usec, r9/r10 = mtime sec/usec.
            // dirfd and atime sec are parked on the stack because the path
            // copy reuses rdi/rsi/rcx. futimesat(261) reads the private
            //32-byte timeval[2]; EINTR restarts like open.
            c.b(&[0x48,0x83,0xff,0x9c]);c.branch(&[0x0f,0x84],"dirfd_ok"); // -100
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"pre_invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"pre_invalid");
            c.label("dirfd_ok");
            c.b(&[0x48,0x81,0xec,0x30,0x10,0,0]); // sub rsp,4144 (path4104 + timeval32 + saved dirfd8)
            c.b(&[0x48,0x89,0xbc,0x24,0x28,0x10,0,0]); // save dirfd at [0x1028]
            c.b(&[0x49,0x89,0xcb]); // r11 = a_sec (rcx)
            c.b(&[0x48,0x81,0xfa,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // path len(rdx)
            c.b(&[0x48,0x89,0xf7]); // rdi = path ptr (was rsi)
            c.b(&[0x48,0x89,0xd6]); // rsi = path len (was rdx)
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]);
            c.b(&[0x4c,0x89,0x9c,0x24,0x08,0x10,0,0]); // [0x1008] a_sec (r11)
            c.b(&[0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // [0x1010] a_usec (r8)
            c.b(&[0x4c,0x89,0x8c,0x24,0x18,0x10,0,0]); // [0x1018] m_sec (r9)
            c.b(&[0x4c,0x89,0x94,0x24,0x20,0x10,0,0]); // [0x1020] m_usec (r10)
            c.b(&[0x48,0x8b,0xbc,0x24,0x28,0x10,0,0]); // rdi = dirfd
            c.b(&[0x48,0x89,0xe6]); // rsi = path
            c.b(&[0x48,0x8d,0x94,0x24,0x08,0x10,0,0]); // rdx = &timeval[0]
            c.label("retry");c.b(&[0xb8,0x05,0x01,0,0,0x0f,0x05]); // mov eax,261
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry");
            c.b(&[0x48,0x81,0xc4,0x30,0x10,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x30,0x10,0,0,0xc3]);
            c.label("pre_invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_utimensat" => {
            // rdi = dirfd (-100 or [0,INT_MAX]), rsi/rdx = path view,
            // rcx = times pointer (the32-byte LE record: a_sec, a_nsec, m_sec,
            // m_nsec as i64 words), r8 = byte length (=32), r9 =
            // AT flags (closed to {0,256,4096,4352}). The helper copies
            // the path, loads the four words into a private timespec[2]
            // record, and issues utimensat(280); EINTR restarts like open.
            c.b(&[0x48,0x81,0xec,0x48,0x10,0,0]); // sub rsp,4168 (path + record + dirfd + flags)
            c.b(&[0x49,0x89,0xca]); // r10 = times ptr (rcx) — survives validation
            c.b(&[0x49,0x83,0xf8,0x20]);c.branch(&[0x0f,0x85],"invalid"); // times byte len ==32
            c.b(&[0x49,0x81,0xf9,0xff,0xff,0,0]);c.branch(&[0x0f,0x87],"invalid"); // flags<=0xffff
            c.b(&[0x44,0x89,0xc8]); // eax = r9d (flags)
            c.b(&[0x25,0xff,0xee,0xff,0xff]); // and eax,~(256|4096)
            c.branch(&[0x0f,0x85],"invalid"); // any other AT bit -> EINVAL
            c.b(&[0x48,0x83,0xff,0x9c]);c.branch(&[0x0f,0x84],"dirfd_ok"); // -100
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.label("dirfd_ok");
            c.b(&[0x89,0xf8]); // eax = dirfd
            c.b(&[0x89,0x84,0x24,0x28,0x10,0,0]); // dirfd dword at [0x1028]
            c.b(&[0x4c,0x89,0x8c,0x24,0x30,0x10,0,0]); // flags at [0x1030] (r9)
            c.b(&[0x48,0x81,0xfa,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // path len(rdx)<=4095
            c.b(&[0x48,0x89,0xf7]); // rdi = path ptr (rsi)
            c.b(&[0x48,0x89,0xd6]); // rsi = path len (rdx)
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid"); // interior NUL
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]);
            // Load the four i64 words from the caller's times record.
            c.b(&[0x49,0x8b,0x12]); // rdx = [r10] a_sec
            c.b(&[0x48,0x89,0x94,0x24,0x08,0x10,0,0]); // [0x1008]
            c.b(&[0x49,0x8b,0x52,0x08]); // a_nsec
            c.b(&[0x48,0x89,0x94,0x24,0x10,0x10,0,0]); // [0x1010]
            c.b(&[0x49,0x8b,0x52,0x10]); // m_sec
            c.b(&[0x48,0x89,0x94,0x24,0x18,0x10,0,0]); // [0x1018]
            c.b(&[0x49,0x8b,0x52,0x18]); // m_nsec
            c.b(&[0x48,0x89,0x94,0x24,0x20,0x10,0,0]); // [0x1020]
            c.b(&[0x48,0x63,0xbc,0x24,0x28,0x10,0,0]); // movsxd rdi, dirfd dword
            c.b(&[0x48,0x89,0xe6]); // rsi = path
            c.b(&[0x48,0x8d,0x94,0x24,0x08,0x10,0,0]); // rdx = &timespec[0]
            c.b(&[0x4c,0x8b,0x94,0x24,0x30,0x10,0,0]); // r10 = flags
            c.label("retry");c.b(&[0xb8,0x18,0x01,0,0]); // mov eax,280
            c.b(&[0x0f,0x05]);
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry");
            c.b(&[0x48,0x81,0xc4,0x48,0x10,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x48,0x10,0,0,0xc3]);
        },
        "__rt_host_openat2" => {
            // rdi = dirfd (-100 or [0,INT_MAX]), rsi/rdx = path view,
            // rcx = open flags (closed to the exact mode mapping0/0x41/
            //0x241), r8 = perm (<=0777), r9 = resolve bits (closed to
            // BENEATH|NO_MAGICLINKS|NO_SYMLINKS|NO_XDEV|IN_ROOT =0x2F).
            // A private24-byte open_how record {flags,mode,resolve} is
            // built next to the path copy; openat2(437) reads it. EINTR
            // restarts like open(257).
            c.b(&[0x48,0x83,0xff,0x9c]);c.branch(&[0x0f,0x84],"dirfd_ok");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"pre_invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"pre_invalid");
            c.label("dirfd_ok");
            c.b(&[0x48,0x83,0xf9,0]);c.branch(&[0x0f,0x84],"flags_ok"); //0 O_RDONLY
            c.b(&[0x48,0x81,0xf9,0x41,0,0,0]);c.branch(&[0x0f,0x84],"flags_ok"); //0x41
            c.b(&[0x48,0x81,0xf9,0x41,0x02,0,0]);c.branch(&[0x0f,0x85],"pre_invalid"); //0x241 else invalid
            c.label("flags_ok");
            c.b(&[0x49,0x81,0xf8,0xff,0x01,0,0]);c.branch(&[0x0f,0x87],"pre_invalid"); // perm<=0777
            c.b(&[0x4c,0x89,0xc8]); // rax = resolve (r9)
            c.b(&[0x25,0xd0,0xff,0xff,0xff]); // and eax,~0x2F (resolve closed set)
            c.branch(&[0x0f,0x85],"pre_invalid"); // resolve bits outside BENEATH..IN_ROOT
            c.b(&[0x49,0x89,0xcb]); // r11 = flags (rcx) — survives the path copy
            c.b(&[0x48,0x81,0xec,0x28,0x10,0,0]); // sub rsp,4136 (path4104 + how24 + dirfd8)
            c.b(&[0x48,0x89,0xbc,0x24,0x20,0x10,0,0]); // save dirfd [0x1020]
            c.b(&[0x48,0x81,0xfa,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // path len(rdx)
            c.b(&[0x48,0x89,0xf7]); // rdi = path ptr
            c.b(&[0x48,0x89,0xd6]); // rsi = path len
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]);
            c.b(&[0x4c,0x89,0x9c,0x24,0x08,0x10,0,0]); // [0x1008] how.flags (r11)
            c.b(&[0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // [0x1010] how.mode (r8)
            c.b(&[0x4c,0x89,0x8c,0x24,0x18,0x10,0,0]); // [0x1018] how.resolve (r9)
            c.b(&[0x48,0x8b,0xbc,0x24,0x20,0x10,0,0]); // rdi = dirfd
            c.b(&[0x48,0x89,0xe6]); // rsi = path
            c.b(&[0x48,0x8d,0x94,0x24,0x08,0x10,0,0]); // rdx = &open_how
            c.b(&[0x41,0xba,24,0,0,0]); // r10 = sizeof(open_how)
            c.label("retry");c.b(&[0xb8,0xb5,1,0,0,0x0f,0x05]); // openat2 =437 =0x1B5
            c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry");
            c.b(&[0x48,0x81,0xc4,0x28,0x10,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x28,0x10,0,0,0xc3]);
            c.label("pre_invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        },
        "__rt_host_res_ids" => {
            // rdi = kind (0 getresuid,1 getresgid), rsi = buffer, rdx =
            // capacity. The kernel writes three32-bit ids through three
            // pointers; all three are derived from the one checked buffer
            // (buf, buf+4, buf+8), which must be exactly12 bytes so a
            // forged slice cannot narrow or widen the writes. Success is0.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x87],"invalid"); // kind<=1
            c.b(&[0x48,0x81,0xfa,12,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // len==12
            c.b(&[0x8d,0x44,0x3f,118]); // lea eax,[rdi+rdi+118] (118/120); mod01 carries the disp8
            c.b(&[0x48,0x89,0xf7]); // rdi = buf
            c.b(&[0x48,0x8d,0x76,4]); // lea rsi,[rsi+4]
            c.b(&[0x48,0x8d,0x57,8]); // lea rdx,[rdi+8]
            c.b(&[0x0f,0x05,0xc3]); // syscall; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_groups_count" => {
            // getgroups(0, NULL): the kernel returns the supplementary
            // set size and writes nothing; with a null list no EFAULT
            // path exists. A negative result is impossible for this
            // shape and is still propagated by the facade.
            c.b(&[0x31,0xff,0x31,0xf6]); // xor edi,edi; xor esi,esi
            c.b(&[0xb8,115,0,0,0,0x0f,0x05,0xc3]); // getgroups; ret
        },
        "__rt_host_groups" => {
            // rdi = gid slots, rsi = buffer, rdx = capacity(bytes). The
            // kernel copies ngroups*4 bytes when ngroups<=slots and
            // returns EINVAL otherwise, so the real protection against a
            // forged slot count is slots <= capacity/4: checked without
            // multiplication, so a huge slot count cannot wrap past the
            // comparison. Negative slots are EINVAL locally, matching
            // the kernel.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid"); // slots<0
            c.b(&[0x48,0x89,0xd0,0x48,0xc1,0xe8,2]); // rax = capacity/4
            c.b(&[0x48,0x39,0xc7]);c.branch(&[0x0f,0x87],"invalid"); // slots<=cap/4
            c.b(&[0xb8,115,0,0,0,0x0f,0x05,0xc3]); // getgroups; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_rlimit" => {
            // rdi = resource, rsi = buffer, rdx = capacity(16). Issues
            // prlimit64(pid0, resource, new_limit = NULL, old = buffer):
            // the new-limit pointer is hard-wired to NULL, so this path
            // can only read limits - no setter exists behind it. The
            // resource word is closed to0..15 with the kernel's own
            // EINVAL, and the buffer must be exactly16 bytes.
            c.b(&[0x48,0x81,0xff,15,0,0,0]);c.branch(&[0x0f,0x87],"invalid"); // resource<=15
            c.b(&[0x48,0x81,0xfa,16,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // len==16
            c.b(&[0x48,0x89,0xf1]); // rcx = old ptr
            c.b(&[0x49,0x89,0xca]); // r10 = old ptr (4th syscall arg lives in r10, not rcx)
            c.b(&[0x31,0xd2]); // rdx = NULL new limit
            c.b(&[0x48,0x89,0xfe]); // rsi = resource
            c.b(&[0x31,0xff]); // rdi = pid0 (self)
            c.b(&[0xb8,46,1,0,0]); // mov eax,302 (prlimit64)
            c.b(&[0x0f,0x05,0xc3]); // syscall; ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_rusage" => {
            // rdi = who (only0 RUSAGE_SELF is accepted), rsi = buffer,
            // rdx = capacity(144). The kernel copy-out of struct rusage
            // on x86-64 is a fixed144 bytes (BSD Reno layout with the
            // always-zero ixrss/idrss/isrss slots), so a smaller buffer
            // would be overrun by the kernel; a forged wider slice is
            // rejected instead of being handed to the kernel.
            // RUSAGE_CHILDREN is deliberately not expressible: it
            // depends on reaping order. Success is0.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x85],"invalid"); // who==0
            c.b(&[0x48,0x81,0xfa,144,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // len==144
            c.b(&[0xb8,98,0,0,0,0x0f,0x05,0xc3]); // getrusage (98); ret
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        },
        "__rt_host_eventfd_open"=>{
            // Closed mode 0..3: semaphore bit 0, nonblocking bit 1.
            // Translate bit 1 to EFD_NONBLOCK; always set EFD_CLOEXEC.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc7]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,3]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xf0,0x83,0xe6,1,0xa8,2]);c.branch(&[0x0f,0x84],"event_mode");
            c.b(&[0x81,0xce,0,8,0,0]); // EFD_NONBLOCK
            c.label("event_mode");
            c.b(&[0x81,0xce,0,0,8,0,0xb8,0x22,1,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_open"|"__rt_host_socket_open6"=>{
            // Only closed stream/datagram kinds; select AF_INET or AF_INET6.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x83,0xff,2]);c.branch(&[0x0f,0x8f],"invalid");
            c.b(&[0xbe,1,0,0,0,0x48,0x83,0xff,1]);c.branch(&[0x0f,0x84],"type_ready");
            c.b(&[0xbe,2,0,0,0]);c.label("type_ready");
            c.b(&[0x81,0xce,0,0,8,0,0xbf]);c.b(&[if name=="__rt_host_socket_open6" {10} else {2},0,0,0]);c.b(&[0x31,0xd2,0xb8,41,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_connect"=>{
            // rdi=fd, rsi=network-order IPv4 value (e.g. 0x7f000001), rdx=port.
            // Build a private zeroed sockaddr_in; no user sockaddr pointer/layout.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc6]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,40,0x48,0x89,0x3c,0x24,0x48,0x89,0x74,0x24,8,0x66,0x89,0x54,0x24,16]);
            c.b(&[0x48,0xc7,0x44,0x24,24,0,0,0,0,0x48,0xc7,0x44,0x24,32,0,0,0,0]);
            c.b(&[0x66,0xc7,0x44,0x24,24,2,0,0x66,0x8b,0x44,0x24,16,0x66,0xc1,0xc0,8,0x66,0x89,0x44,0x24,26]);
            c.b(&[0x8b,0x44,0x24,8,0x0f,0xc8,0x89,0x44,0x24,28]);
            c.b(&[0x48,0x8b,0x3c,0x24,0x48,0x8d,0x74,0x24,24,0xba,16,0,0,0,0xb8,42,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xc4,40,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_bind"=>{
            // rdi=fd, rsi=network-order IPv4 value, rdx=port (zero is valid for bind).
            // sockaddr_in stays private and fully initialized on the stack.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc6]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,40,0x48,0x89,0x3c,0x24,0x48,0x89,0x74,0x24,8,0x66,0x89,0x54,0x24,16]);
            c.b(&[0x48,0xc7,0x44,0x24,24,0,0,0,0,0x48,0xc7,0x44,0x24,32,0,0,0,0]);
            c.b(&[0x66,0xc7,0x44,0x24,24,2,0,0x66,0x8b,0x44,0x24,16,0x66,0xc1,0xc0,8,0x66,0x89,0x44,0x24,26]);
            c.b(&[0x8b,0x44,0x24,8,0x0f,0xc8,0x89,0x44,0x24,28]);
            c.b(&[0x48,0x8b,0x3c,0x24,0x48,0x8d,0x74,0x24,24,0xba,16,0,0,0,0xb8,49,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x83,0xc4,40,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_connect6"|"__rt_host_socket_bind6"=>{
            // fd, IPv6 network-order high/low words, port, scope ID.
            // Construct a fully initialized sockaddr_in6 privately on stack.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            if name=="__rt_host_socket_connect6" {c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x8c],"invalid");}
            c.b(&[0x48,0x81,0xf9,0xff,0xff,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x49,0x39,0xc0]);c.branch(&[0x0f,0x87],"invalid");
            // sockaddr: family=10, port htons, flowinfo=0, address words bswap,
            // scope u32 native-endian. Additional stack bytes zeroed too.
            c.b(&[0x48,0x83,0xec,32,0x48,0xc7,0x04,0x24,0,0,0,0,0x48,0xc7,0x44,0x24,8,0,0,0,0,0x48,0xc7,0x44,0x24,16,0,0,0,0,0x48,0xc7,0x44,0x24,24,0,0,0,0]);
            c.b(&[0x66,0xc7,0x04,0x24,10,0,0x66,0xc1,0xc1,8,0x66,0x89,0x4c,0x24,2,0x48,0x0f,0xce,0x48,0x89,0x74,0x24,8,0x48,0x0f,0xca,0x48,0x89,0x54,0x24,16,0x44,0x89,0x44,0x24,24]);
            c.b(&[0x48,0x89,0xe6,0xba,28,0,0,0,0xb8]);c.b(&[if name=="__rt_host_socket_connect6" {42} else {49},0,0,0]);c.b(&[0x0f,0x05,0x48,0x83,0xc4,32,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_listen"=>{
            // fd=rdi, backlog=rsi; keep this API within Linux SOMAXCONN bounds.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xfe,0,0x10,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,50,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_shutdown"=>{
            // shutdown(fd, how): checked fd and closed Linux SHUT_RD/WR/RDWR.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,48,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_nonblocking"=>{
            // fcntl(F_GETFL), then fcntl(F_SETFL) with just O_NONBLOCK
            // changed. A concurrent F_SETFL through an alias may race.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x57,0x56,0xbe,3,0,0,0,0x31,0xd2,0xb8,72,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x48,0x89,0xc2,0x48,0x81,0xe2,0xff,0xf7,0xff,0xff,0x48,0x83,0x3c,0x24,0]);c.branch(&[0x0f,0x84],"set");
            c.b(&[0x48,0x81,0xca,0,8,0,0]);
            c.label("set");c.b(&[0x48,0x8b,0x7c,0x24,8,0xbe,4,0,0,0,0xb8,72,0,0,0,0x0f,0x05]);
            c.label("done");c.b(&[0x48,0x83,0xc4,16,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_local"|"__rt_host_socket_peer"=>{
            // fd, initialized mutable output pointer, capacity. Kernel writes
            // to private zeroed sockaddr_storage and socklen, never caller memory.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,28]);c.branch(&[0x0f,0x82],"invalid");
            // Save caller pointer, allocate 40 bytes: private 32-byte address,
            // socklen and padding. Zero all address bytes before syscall.
            c.b(&[0x56,0x48,0x83,0xec,40,0x48,0x31,0xc0,0x48,0x89,0x04,0x24,0x48,0x89,0x44,0x24,8,0x48,0x89,0x44,0x24,16,0x48,0x89,0x44,0x24,24,0xc7,0x44,0x24,32,32,0,0,0]);
            c.b(&[0x48,0x89,0xe6,0x48,0x8d,0x54,0x24,32,0xb8]);c.b(&[if name=="__rt_host_socket_local" {51} else {52},0,0,0]);
            c.b(&[0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            // IPv4 records have len 16; IPv6 records len 28. Reject all other
            // families and truncated/oversize results before copying anything.
            c.b(&[0x0f,0xb7,0x04,0x24,0x83,0xf8,2]);c.branch(&[0x0f,0x84],"ipv4");
            c.b(&[0x83,0xf8,10]);c.branch(&[0x0f,0x85],"bad_record");
            c.b(&[0x83,0x7c,0x24,32,28]);c.branch(&[0x0f,0x85],"bad_record");c.branch(&[0xe9],"publish");
            c.label("ipv4");c.b(&[0x83,0x7c,0x24,32,16]);c.branch(&[0x0f,0x85],"bad_record");
            c.label("publish");c.b(&[0x48,0x8b,0x54,0x24,40,0x48,0x8b,0x04,0x24,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8,0x48,0x89,0x42,8,0x48,0x8b,0x44,0x24,16,0x48,0x89,0x42,16,0x8b,0x44,0x24,24,0x89,0x42,24,0xb8,28,0,0,0]);c.branch(&[0xe9],"done");
            c.label("bad_record");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,48,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_accept"=>{
            // accept4(fd, NULL, NULL, SOCK_CLOEXEC), retry only EINTR.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.label("accept");c.b(&[0x31,0xf6,0x31,0xd2,0x41,0xba,0,0,8,0,0xb8,0x20,1,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"accept");c.b(&[0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_pair"=>{
            // socketpair(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0, private int[2]).
            c.b(&[0x48,0x83,0xec,24,0xbf,1,0,0,0,0xbe,1,0,8,0,0x31,0xd2,0x49,0x89,0xe2,0xb8,53,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"cleanup");
            c.b(&[0x8b,0x04,0x24,0x8b,0x54,0x24,4,0x48,0xc1,0xe2,32,0x48,0x09,0xd0]);
            c.label("cleanup");c.b(&[0x48,0x83,0xc4,24,0xc3]);
        }
        "__rt_host_socket_multicast_interface"=>{
            // fd, family (4/6), IPv4 interface address or IPv6 ifindex.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,4]);c.branch(&[0x0f,0x84],"ipv4");
            c.b(&[0x48,0x83,0xfe,6]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x89,0x14,0x24,0xbe,41,0,0,0,0xba,17,0,0,0]);c.branch(&[0xe9],"set");
            c.label("ipv4");c.b(&[0x48,0x83,0xec,16,0x0f,0xca,0x89,0x14,0x24,0x31,0xf6,0xba,32,0,0,0]);
            c.label("set");c.b(&[0x49,0x89,0xe2,0x41,0xb8,4,0,0,0,0xb8,54,0,0,0,0x0f,0x05,0x48,0x83,0xc4,16,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_ip_option"=>{
            // fd, family 4/6, option (0 unicast hops / 1 multicast hops /
            // 2 multicast loop), value. Closed option set, bounded values.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xf9,0xff,0,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,2]);c.branch(&[0x0f,0x85],"family");
            c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x87],"invalid");
            c.label("family");c.b(&[0x48,0x83,0xfe,4]);c.branch(&[0x0f,0x84],"ipv4");
            c.b(&[0x48,0x83,0xfe,6]);c.branch(&[0x0f,0x85],"invalid");
            // IPV6_UNICAST_HOPS=16, IPV6_MULTICAST_HOPS=18, LOOP=19.
            c.b(&[0x48,0x83,0xfa,0]);c.branch(&[0x0f,0x85],"v6_multicast");c.b(&[0xba,16,0,0,0]);c.branch(&[0xe9],"v6_level");
            c.label("v6_multicast");c.b(&[0x48,0x83,0xc2,17]);
            c.label("v6_level");c.b(&[0xbe,41,0,0,0]);c.branch(&[0xe9],"set");
            c.label("ipv4");c.b(&[0x48,0x83,0xfa,0]);c.branch(&[0x0f,0x85],"v4_multicast");c.b(&[0xba,2,0,0,0]);c.branch(&[0xe9],"v4_level");
            c.label("v4_multicast");c.b(&[0x48,0x83,0xc2,32]);
            c.label("v4_level");c.b(&[0x31,0xf6]);
            c.label("set");c.b(&[0x48,0x83,0xec,16,0x89,0x0c,0x24,0x49,0x89,0xe2,0x41,0xb8,4,0,0,0,0xb8,54,0,0,0,0x0f,0x05,0x48,0x83,0xc4,16,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_multicast"=>{
            // fd, high, low, interface u32, op (0/1 IPv4 join/leave,
            // 2/3 IPv6 join/leave). sockaddr-like request is private.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,0xff,0xff,0xff,0xff,0x48,0x39,0xc1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x83,0xf8,3]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x83,0xf8,2]);c.branch(&[0x0f,0x83],"ipv6");
            // IPv4: high must be zero, group u32 and 224/4.
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x39,0xc2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xd0,0x48,0xc1,0xe8,28,0x83,0xf8,14]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xec,24,0x0f,0xca,0x89,0x14,0x24,0x0f,0xc9,0x89,0x4c,0x24,4,0x4c,0x89,0xc2,0x48,0x83,0xc2,35,0x31,0xf6,0x49,0x89,0xe2,0x41,0xb8,8,0,0,0]);c.branch(&[0xe9],"call");
            // IPv6: first address byte must be ff, interface is numeric index.
            c.label("ipv6");c.b(&[0x48,0x89,0xf0,0x48,0xc1,0xe8,56,0x3d,0xff,0,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xec,24,0x48,0x0f,0xce,0x48,0x89,0x34,0x24,0x48,0x0f,0xca,0x48,0x89,0x54,0x24,8,0x89,0x4c,0x24,16,0x4c,0x89,0xc2,0x48,0x83,0xc2,18,0xbe,41,0,0,0,0x49,0x89,0xe2,0x41,0xb8,20,0,0,0]);
            c.label("call");c.b(&[0xb8,54,0,0,0,0x0f,0x05,0x48,0x83,0xc4,24,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_disconnect"=>{
            // UDP disconnect via a private initialized sockaddr(AF_UNSPEC).
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x31,0xc0,0x48,0x89,0x04,0x24,0x48,0x89,0x44,0x24,8,0x48,0x89,0xe6,0xba,16,0,0,0,0xb8,42,0,0,0,0x0f,0x05,0x48,0x83,0xc4,16,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_error"=>{
            // getsockopt(SOL_SOCKET, SO_ERROR) into a private initialized int.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,24,0xc7,0x04,0x24,0,0,0,0,0xc7,0x44,0x24,4,4,0,0,0,0xbe,1,0,0,0,0xba,4,0,0,0,0x49,0x89,0xe2,0x4c,0x8d,0x44,0x24,4,0xb8,55,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x83,0x7c,0x24,4,4]);c.branch(&[0x0f,0x85],"bad");
            c.b(&[0x8b,0x04,0x24,0x3d,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"bad");c.branch(&[0xe9],"done");
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,24,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_timeout"=>{
            // fd, closed option (0 receive / 1 send), nonnegative ms.
            // Convert privately to 64-bit Linux timeval (seconds, microseconds).
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,32,0x48,0x89,0x7c,0x24,16,0x48,0x89,0x74,0x24,24,0x48,0x89,0xd0,0x31,0xd2,0xb9,0xe8,3,0,0,0x48,0xf7,0xf1,0x48,0x89,0x04,0x24,0x48,0x69,0xd2,0xe8,3,0,0,0x48,0x89,0x54,0x24,8]);
            c.b(&[0x48,0x8b,0x7c,0x24,16,0x48,0x8b,0x54,0x24,24,0x48,0x83,0xc2,20,0xbe,1,0,0,0,0x49,0x89,0xe2,0x41,0xb8,16,0,0,0,0xb8,54,0,0,0,0x0f,0x05,0x48,0x83,0xc4,32,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_option"=>{
            // option 1 = SO_REUSEADDR, 2 = TCP_NODELAY, 3 = IPV6_V6ONLY.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x84],"reuse");
            c.b(&[0x48,0x83,0xfe,3]);c.branch(&[0x0f,0x84],"ipv6_only");
            c.b(&[0x48,0x83,0xfe,4]);c.branch(&[0x0f,0x84],"reuse_port");
            c.b(&[0x48,0x83,0xfe,5]);c.branch(&[0x0f,0x84],"broadcast");
            c.b(&[0x48,0x83,0xfe,6]);c.branch(&[0x0f,0x84],"keepalive");
            c.b(&[0x48,0x83,0xfe,2]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,6,0,0,0,0xba,1,0,0,0]);
            c.branch(&[0xe9],"set");
            c.label("ipv6_only");c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,41,0,0,0,0xba,26,0,0,0]);
            c.branch(&[0xe9],"set");
            c.label("reuse_port");c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,1,0,0,0,0xba,15,0,0,0]);
            c.branch(&[0xe9],"set");
            c.label("broadcast");c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,1,0,0,0,0xba,6,0,0,0]);
            c.branch(&[0xe9],"set");
            c.label("keepalive");c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,1,0,0,0,0xba,9,0,0,0]);
            c.branch(&[0xe9],"set");
            c.label("reuse");c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,16,0x48,0x89,0x3c,0x24,0x89,0x54,0x24,8,0xbe,1,0,0,0,0xba,2,0,0,0]);
            c.label("set");c.b(&[0x49,0x89,0xe2,0x41,0xb8,4,0,0,0,0x48,0x8b,0x3c,0x24,0xb8,54,0,0,0,0x0f,0x05,0x48,0x83,0xc4,16,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_recv_from"=>{
            // Payload slice and source output slice are independently checked.
            // Kernel writes the source address into private initialized storage.
            // MSG_TRUNC returns full datagram length even when payload truncates.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x39,0xd1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x29,0xca,0x49,0x39,0xd0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x83,0xfa,28]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x83,0xec,56,0x4c,0x89,0x4c,0x24,40,0x48,0x01,0xce,0x4c,0x89,0xc2,0x49,0x89,0xe0,0x4c,0x8d,0x4c,0x24,32,0x41,0xba,32,0,0,0]);
            c.label("io");c.b(&[0x48,0x31,0xc0,0x48,0x89,0x04,0x24,0x48,0x89,0x44,0x24,8,0x48,0x89,0x44,0x24,16,0x48,0x89,0x44,0x24,24,0xc7,0x44,0x24,32,32,0,0,0,0xb8,45,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"done");
            c.b(&[0x48,0x89,0x44,0x24,48,0x0f,0xb7,0x04,0x24,0x83,0xf8,2]);c.branch(&[0x0f,0x84],"ipv4");
            c.b(&[0x83,0xf8,10]);c.branch(&[0x0f,0x85],"bad_record");
            c.b(&[0x83,0x7c,0x24,32,28]);c.branch(&[0x0f,0x85],"bad_record");c.branch(&[0xe9],"publish");
            c.label("ipv4");c.b(&[0x83,0x7c,0x24,32,16]);c.branch(&[0x0f,0x85],"bad_record");
            c.label("publish");c.b(&[0x48,0x8b,0x54,0x24,40,0x48,0x8b,0x04,0x24,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8,0x48,0x89,0x42,8,0x48,0x8b,0x44,0x24,16,0x48,0x89,0x42,16,0x8b,0x44,0x24,24,0x89,0x42,24,0x48,0x8b,0x44,0x24,48]);c.branch(&[0xe9],"done");
            c.label("bad_record");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
            c.label("done");c.b(&[0x48,0x83,0xc4,56,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_send_to"=>{
            // fd=rdi, payload ptr=rsi, len=rdx, offset=rcx, count=r8,
            // initialized address ptr=r9, len=r10. Copy checked address to
            // private storage; only AF_INET/AF_INET6 and nonzero port accepted.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x39,0xd1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x29,0xca,0x49,0x39,0xd0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x83,0xfa,28]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x41,0x0f,0xb7,0x01,0x83,0xf8,2]);c.branch(&[0x0f,0x84],"v4");
            c.b(&[0x83,0xf8,10]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0xb8,28,0,0,0]);c.branch(&[0xe9],"address");
            c.label("v4");c.b(&[0xb8,16,0,0,0]);
            c.label("address");c.b(&[0x66,0x41,0x83,0x79,2,0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x83,0xec,32,0x49,0x8b,0x11,0x48,0x89,0x14,0x24,0x49,0x8b,0x51,8,0x48,0x89,0x54,0x24,8,0x49,0x8b,0x51,16,0x48,0x89,0x54,0x24,16,0x41,0x8b,0x51,24,0x89,0x54,0x24,24]);
            c.b(&[0x48,0x01,0xce,0x4c,0x89,0xc2,0x49,0x89,0xe0,0x49,0x89,0xc1,0x41,0xba,0,0x40,0,0]);
            c.label("io");c.b(&[0xb8,44,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");
            c.b(&[0x48,0x83,0xc4,32,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_socket_sendmsg" => {
            // rdi=fd, rsi/rdx=first ptr/len, rcx/r8=second ptr/len, r9=flags
            // (sendmsg). Private zeroed iovec[2] + msghdr (56B) on stack:
            // msg_name=NULL, namelen=0, msg_iov=iovec, iovlen=2, control=
            // NULL, controllen=0, msg_flags=0. Flags closed to the send
            // subset 0xC840 (DONTWAIT|CONFIRM|NOSIGNAL|MORE) before any
            // stack use. EINTR retried with fully reloaded arguments
            // (-EINTR means zero bytes moved). Out-of-interval negative
            // results normalize to -EIO; the facade shape-checks the count.
            c.b(&[72,129,255,255,255,255,127]); // cmp    rdi,0x7fffffff
            c.branch(&[0x0f,0x87],"invalid"); // ja     ce <invalid>
            c.b(&[77,133,201]); // test   r9,r9
            c.branch(&[0x0f,0x88],"invalid"); // js     ce <invalid>
            c.b(&[68,137,200]); // mov    eax,r9d
            c.b(&[37,191,55,255,255]); // and    eax,0xffff37bf
            c.branch(&[0x0f,0x85],"invalid"); // jne    ce <invalid>
            c.b(&[72,129,236,136,0,0,0]); // sub    rsp,0x88
            c.b(&[72,137,116,36,88]); // mov    QWORD PTR [rsp+0x58],rsi
            c.b(&[72,137,84,36,96]); // mov    QWORD PTR [rsp+0x60],rdx
            c.b(&[72,137,76,36,104]); // mov    QWORD PTR [rsp+0x68],rcx
            c.b(&[76,137,68,36,112]); // mov    QWORD PTR [rsp+0x70],r8
            c.b(&[76,137,76,36,120]); // mov    QWORD PTR [rsp+0x78],r9
            c.b(&[72,137,188,36,128,0,0,0]); // mov    QWORD PTR [rsp+0x80],rdi
            c.b(&[49,192]); // xor    eax,eax
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[185,88,0,0,0]); // mov    ecx,0x58
            c.b(&[252]); // cld
            c.b(&[243,170]); // rep stos BYTE PTR es:[rdi],al
            c.b(&[72,139,68,36,88]); // mov    rax,QWORD PTR [rsp+0x58]
            c.b(&[72,137,4,36]); // mov    QWORD PTR [rsp],rax
            c.b(&[72,139,68,36,96]); // mov    rax,QWORD PTR [rsp+0x60]
            c.b(&[72,137,68,36,8]); // mov    QWORD PTR [rsp+0x8],rax
            c.b(&[72,139,68,36,104]); // mov    rax,QWORD PTR [rsp+0x68]
            c.b(&[72,137,68,36,16]); // mov    QWORD PTR [rsp+0x10],rax
            c.b(&[72,139,68,36,112]); // mov    rax,QWORD PTR [rsp+0x70]
            c.b(&[72,137,68,36,24]); // mov    QWORD PTR [rsp+0x18],rax
            c.b(&[72,141,4,36]); // lea    rax,[rsp]
            c.b(&[72,137,68,36,48]); // mov    QWORD PTR [rsp+0x30],rax
            c.b(&[72,199,68,36,56,2,0,0,0]); // mov    QWORD PTR [rsp+0x38],0x2
            c.label("invoke");
            c.b(&[72,139,188,36,128,0,0,0]); // mov    rdi,QWORD PTR [rsp+0x80]
            c.b(&[72,141,116,36,32]); // lea    rsi,[rsp+0x20]
            c.b(&[72,139,84,36,120]); // mov    rdx,QWORD PTR [rsp+0x78]
            c.b(&[184,46,0,0,0]); // mov    eax,0x2e
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     93 <invoke>
            c.b(&[72,133,192]); // test   rax,rax
            c.branch(&[0x0f,0x89],"done"); // jns    c6 <done>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8d],"done"); // jge    c6 <done>
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.label("done");
            c.b(&[72,129,196,136,0,0,0]); // add    rsp,0x88
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_socket_recvmsg" => {
            // recvmsg twin of __rt_host_socket_sendmsg with the receive
            // flag subset 0x162 (DONTWAIT|PEEK|TRUNC|WAITALL). msg_flags
            // written by the kernel into the private msghdr is discarded.
            c.b(&[72,129,255,255,255,255,127]); // cmp    rdi,0x7fffffff
            c.branch(&[0x0f,0x87],"invalid"); // ja     ce <invalid>
            c.b(&[77,133,201]); // test   r9,r9
            c.branch(&[0x0f,0x88],"invalid"); // js     ce <invalid>
            c.b(&[68,137,200]); // mov    eax,r9d
            c.b(&[37,157,254,255,255]); // and    eax,0xfffffe9d
            c.branch(&[0x0f,0x85],"invalid"); // jne    ce <invalid>
            c.b(&[72,129,236,136,0,0,0]); // sub    rsp,0x88
            c.b(&[72,137,116,36,88]); // mov    QWORD PTR [rsp+0x58],rsi
            c.b(&[72,137,84,36,96]); // mov    QWORD PTR [rsp+0x60],rdx
            c.b(&[72,137,76,36,104]); // mov    QWORD PTR [rsp+0x68],rcx
            c.b(&[76,137,68,36,112]); // mov    QWORD PTR [rsp+0x70],r8
            c.b(&[76,137,76,36,120]); // mov    QWORD PTR [rsp+0x78],r9
            c.b(&[72,137,188,36,128,0,0,0]); // mov    QWORD PTR [rsp+0x80],rdi
            c.b(&[49,192]); // xor    eax,eax
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[185,88,0,0,0]); // mov    ecx,0x58
            c.b(&[252]); // cld
            c.b(&[243,170]); // rep stos BYTE PTR es:[rdi],al
            c.b(&[72,139,68,36,88]); // mov    rax,QWORD PTR [rsp+0x58]
            c.b(&[72,137,4,36]); // mov    QWORD PTR [rsp],rax
            c.b(&[72,139,68,36,96]); // mov    rax,QWORD PTR [rsp+0x60]
            c.b(&[72,137,68,36,8]); // mov    QWORD PTR [rsp+0x8],rax
            c.b(&[72,139,68,36,104]); // mov    rax,QWORD PTR [rsp+0x68]
            c.b(&[72,137,68,36,16]); // mov    QWORD PTR [rsp+0x10],rax
            c.b(&[72,139,68,36,112]); // mov    rax,QWORD PTR [rsp+0x70]
            c.b(&[72,137,68,36,24]); // mov    QWORD PTR [rsp+0x18],rax
            c.b(&[72,141,4,36]); // lea    rax,[rsp]
            c.b(&[72,137,68,36,48]); // mov    QWORD PTR [rsp+0x30],rax
            c.b(&[72,199,68,36,56,2,0,0,0]); // mov    QWORD PTR [rsp+0x38],0x2
            c.label("invoke");
            c.b(&[72,139,188,36,128,0,0,0]); // mov    rdi,QWORD PTR [rsp+0x80]
            c.b(&[72,141,116,36,32]); // lea    rsi,[rsp+0x20]
            c.b(&[72,139,84,36,120]); // mov    rdx,QWORD PTR [rsp+0x78]
            c.b(&[184,47,0,0,0]); // mov    eax,0x2f
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     93 <invoke>
            c.b(&[72,133,192]); // test   rax,rax
            c.branch(&[0x0f,0x89],"done"); // jns    c6 <done>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8d],"done"); // jge    c6 <done>
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.label("done");
            c.b(&[72,129,196,136,0,0,0]); // add    rsp,0x88
            c.b(&[195]); // ret
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_socket_sendmmsg" => {
            // rdi=fd, rsi/rdx=first slice ptr/len, rcx/r8=second slice
            // ptr/len, r9=closed send flag bits (sendmmsg: two messages,
            // one iovec each). Private zeroed iovec[2] + mmsghdr[2] (56B
            // msghdr + msg_len each). EINTR retried; the kernel reports a
            // positive count instead whenever >=1 message moved, so -EINTR
            // means zero progress. Counts outside 0..=2 -> -EIO.
            c.b(&[72,129,255,255,255,255,127]); // cmp    rdi,0x7fffffff
            c.branch(&[0x0f,0x87],"invalid"); // ja     107 <invalid>
            c.b(&[77,133,201]); // test   r9,r9
            c.branch(&[0x0f,0x88],"invalid"); // js     107 <invalid>
            c.b(&[68,137,200]); // mov    eax,r9d
            c.b(&[37,191,55,255,255]); // and    eax,0xffff37bf
            c.branch(&[0x0f,0x85],"invalid"); // jne    107 <invalid>
            c.b(&[72,129,236,208,0,0,0]); // sub    rsp,0xd0
            c.b(&[72,137,180,36,160,0,0,0]); // mov    QWORD PTR [rsp+0xa0],rsi
            c.b(&[72,137,148,36,168,0,0,0]); // mov    QWORD PTR [rsp+0xa8],rdx
            c.b(&[72,137,140,36,176,0,0,0]); // mov    QWORD PTR [rsp+0xb0],rcx
            c.b(&[76,137,132,36,184,0,0,0]); // mov    QWORD PTR [rsp+0xb8],r8
            c.b(&[76,137,140,36,192,0,0,0]); // mov    QWORD PTR [rsp+0xc0],r9
            c.b(&[72,137,188,36,200,0,0,0]); // mov    QWORD PTR [rsp+0xc8],rdi
            c.b(&[49,192]); // xor    eax,eax
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[185,160,0,0,0]); // mov    ecx,0xa0
            c.b(&[252]); // cld
            c.b(&[243,170]); // rep stos BYTE PTR es:[rdi],al
            c.b(&[72,139,132,36,160,0,0,0]); // mov    rax,QWORD PTR [rsp+0xa0]
            c.b(&[72,137,4,36]); // mov    QWORD PTR [rsp],rax
            c.b(&[72,139,132,36,168,0,0,0]); // mov    rax,QWORD PTR [rsp+0xa8]
            c.b(&[72,137,68,36,8]); // mov    QWORD PTR [rsp+0x8],rax
            c.b(&[72,139,132,36,176,0,0,0]); // mov    rax,QWORD PTR [rsp+0xb0]
            c.b(&[72,137,68,36,16]); // mov    QWORD PTR [rsp+0x10],rax
            c.b(&[72,139,132,36,184,0,0,0]); // mov    rax,QWORD PTR [rsp+0xb8]
            c.b(&[72,137,68,36,24]); // mov    QWORD PTR [rsp+0x18],rax
            c.b(&[72,141,4,36]); // lea    rax,[rsp]
            c.b(&[72,137,68,36,48]); // mov    QWORD PTR [rsp+0x30],rax
            c.b(&[72,199,68,36,56,1,0,0,0]); // mov    QWORD PTR [rsp+0x38],0x1
            c.b(&[72,141,68,36,16]); // lea    rax,[rsp+0x10]
            c.b(&[72,137,68,36,112]); // mov    QWORD PTR [rsp+0x70],rax
            c.b(&[72,199,68,36,120,1,0,0,0]); // mov    QWORD PTR [rsp+0x78],0x1
            c.label("invoke");
            c.b(&[72,139,188,36,200,0,0,0]); // mov    rdi,QWORD PTR [rsp+0xc8]
            c.b(&[72,141,116,36,32]); // lea    rsi,[rsp+0x20]
            c.b(&[186,2,0,0,0]); // mov    edx,0x2
            c.b(&[76,139,148,36,192,0,0,0]); // mov    r10,QWORD PTR [rsp+0xc0]
            c.b(&[184,51,1,0,0]); // mov    eax,0x133
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     c1 <invoke>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8c],"bad"); // jl     fe <bad>
            c.b(&[72,131,248,2]); // cmp    rax,0x2
            c.branch(&[0x0f,0x8f],"bad"); // jg     fe <bad>
            c.label("done");
            c.b(&[72,129,196,208,0,0,0]); // add    rsp,0xd0
            c.b(&[195]); // ret
            c.label("bad");
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.branch(&[0xe9],"done"); // jmp    f6 <done>
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_socket_recvmmsg" => {
            // rdi=fd, rsi/rdx + rcx/r8 = the two message slices, r9/r10 =
            // record ptr/len (>=12B): [flags u32 caller-written][len0 u32]
            // [len1 u32] (recvmmsg, timeout=NULL). Flags are validated
            // against the receive subset from the record itself. The lens
            // words are zeroed before every attempt and filled from the
            // private mmsghdr msg_len words only on a validated 0..=2
            // count; error returns publish nothing.
            c.b(&[72,129,255,255,255,255,127]); // cmp    rdi,0x7fffffff
            c.branch(&[0x0f,0x87],"invalid"); // ja     149 <invalid>
            c.b(&[73,131,250,12]); // cmp    r10,0xc
            c.branch(&[0x0f,0x82],"invalid"); // jb     149 <invalid>
            c.b(&[65,139,1]); // mov    eax,DWORD PTR [r9]
            c.b(&[133,192]); // test   eax,eax
            c.branch(&[0x0f,0x88],"invalid"); // js     149 <invalid>
            c.b(&[37,157,254,255,255]); // and    eax,0xfffffe9d
            c.branch(&[0x0f,0x85],"invalid"); // jne    149 <invalid>
            c.b(&[72,129,236,216,0,0,0]); // sub    rsp,0xd8
            c.b(&[72,137,180,36,160,0,0,0]); // mov    QWORD PTR [rsp+0xa0],rsi
            c.b(&[72,137,148,36,168,0,0,0]); // mov    QWORD PTR [rsp+0xa8],rdx
            c.b(&[72,137,140,36,176,0,0,0]); // mov    QWORD PTR [rsp+0xb0],rcx
            c.b(&[76,137,132,36,184,0,0,0]); // mov    QWORD PTR [rsp+0xb8],r8
            c.b(&[76,137,140,36,192,0,0,0]); // mov    QWORD PTR [rsp+0xc0],r9
            c.b(&[65,139,1]); // mov    eax,DWORD PTR [r9] (reload unmasked flags: validation AND destroyed eax)
            c.b(&[72,137,132,36,200,0,0,0]); // mov    QWORD PTR [rsp+0xc8],rax
            c.b(&[72,137,188,36,208,0,0,0]); // mov    QWORD PTR [rsp+0xd0],rdi
            c.b(&[49,192]); // xor    eax,eax
            c.b(&[72,141,60,36]); // lea    rdi,[rsp]
            c.b(&[185,160,0,0,0]); // mov    ecx,0xa0
            c.b(&[252]); // cld
            c.b(&[243,170]); // rep stos BYTE PTR es:[rdi],al
            c.b(&[72,139,132,36,160,0,0,0]); // mov    rax,QWORD PTR [rsp+0xa0]
            c.b(&[72,137,4,36]); // mov    QWORD PTR [rsp],rax
            c.b(&[72,139,132,36,168,0,0,0]); // mov    rax,QWORD PTR [rsp+0xa8]
            c.b(&[72,137,68,36,8]); // mov    QWORD PTR [rsp+0x8],rax
            c.b(&[72,139,132,36,176,0,0,0]); // mov    rax,QWORD PTR [rsp+0xb0]
            c.b(&[72,137,68,36,16]); // mov    QWORD PTR [rsp+0x10],rax
            c.b(&[72,139,132,36,184,0,0,0]); // mov    rax,QWORD PTR [rsp+0xb8]
            c.b(&[72,137,68,36,24]); // mov    QWORD PTR [rsp+0x18],rax
            c.b(&[72,141,4,36]); // lea    rax,[rsp]
            c.b(&[72,137,68,36,48]); // mov    QWORD PTR [rsp+0x30],rax
            c.b(&[72,199,68,36,56,1,0,0,0]); // mov    QWORD PTR [rsp+0x38],0x1
            c.b(&[72,141,68,36,16]); // lea    rax,[rsp+0x10]
            c.b(&[72,137,68,36,112]); // mov    QWORD PTR [rsp+0x70],rax
            c.b(&[72,199,68,36,120,1,0,0,0]); // mov    QWORD PTR [rsp+0x78],0x1
            c.label("invoke");
            c.b(&[72,139,188,36,192,0,0,0]); // mov    rdi,QWORD PTR [rsp+0xc0]
            c.b(&[72,199,71,4,0,0,0,0]); // mov    QWORD PTR [rdi+0x4],0x0
            c.b(&[72,139,188,36,208,0,0,0]); // mov    rdi,QWORD PTR [rsp+0xd0]
            c.b(&[72,141,116,36,32]); // lea    rsi,[rsp+0x20]
            c.b(&[186,2,0,0,0]); // mov    edx,0x2
            c.b(&[76,139,148,36,200,0,0,0]); // mov    r10,QWORD PTR [rsp+0xc8]
            c.b(&[77,49,192]); // xor    r8,r8
            c.b(&[184,43,1,0,0]); // mov    eax,0x12b
            c.b(&[15,5]); // syscall
            c.b(&[72,131,248,252]); // cmp    rax,0xfffffffffffffffc
            c.branch(&[0x0f,0x84],"invoke"); // je     d2 <invoke>
            c.b(&[72,61,1,240,255,255]); // cmp    rax,0xfffffffffffff001
            c.branch(&[0x0f,0x8c],"bad"); // jl     140 <bad>
            c.b(&[72,131,248,2]); // cmp    rax,0x2
            c.branch(&[0x0f,0x8f],"bad"); // jg     140 <bad>
            c.b(&[72,133,192]); // test   rax,rax
            c.branch(&[0x0f,0x88],"done"); // js     138 <done>
            c.b(&[72,139,188,36,192,0,0,0]); // mov    rdi,QWORD PTR [rsp+0xc0]
            c.b(&[139,76,36,88]); // mov    ecx,DWORD PTR [rsp+0x58]
            c.b(&[137,79,4]); // mov    DWORD PTR [rdi+0x4],ecx
            c.b(&[139,140,36,152,0,0,0]); // mov    ecx,DWORD PTR [rsp+0x98]
            c.b(&[137,79,8]); // mov    DWORD PTR [rdi+0x8],ecx
            c.label("done");
            c.b(&[72,129,196,216,0,0,0]); // add    rsp,0xd8
            c.b(&[195]); // ret
            c.label("bad");
            c.b(&[72,199,192,251,255,255,255]); // mov    rax,0xfffffffffffffffb
            c.branch(&[0xe9],"done"); // jmp    138 <done>
            c.label("invalid");
            c.b(&[72,199,192,234,255,255,255]); // mov    rax,0xffffffffffffffea
            c.b(&[195]); // ret
        },
        "__rt_host_socket_send"|"__rt_host_socket_recv"=>{
            // fd=rdi, bytes=rsi, capacity=rdx, offset=rcx, count=r8.
            c.b(&[0x48,0x83,0xff,0]);c.branch(&[0x0f,0x8c],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x39,0xd1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x29,0xca,0x49,0x39,0xd0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x01,0xce,0x4c,0x89,0xc2]);
            if name=="__rt_host_socket_send" {
                // sendto(..., MSG_NOSIGNAL, NULL, 0) avoids SIGPIPE process death.
                c.label("io");c.b(&[0x41,0xba,0,0x40,0,0,0x45,0x31,0xc0,0x45,0x31,0xc9,0xb8,44,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");c.b(&[0xc3]);
            } else {
                // recvfrom(..., 0, NULL, NULL); retry EINTR as no bytes were consumed.
                c.label("io");c.b(&[0x45,0x31,0xd2,0x45,0x31,0xc0,0x45,0x31,0xc9,0xb8,45,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");c.b(&[0xc3]);
            }
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_advise"|"__rt_page_map"|"__rt_page_protect"|"__rt_page_unmap"|"__rt_page_len"|"__rt_page_read"|"__rt_page_write"|"__rt_page_msync"|"__rt_page_mincore"|"__rt_page_mlock"|"__rt_page_munlock"|"__rt_page_mlock2"|"__rt_page_futex_waitv"|"__rt_page_futex_wake"=>return page_map(name),
        // OwnedBuf ABI remains [word_count, zeroed payload...]. Each live
        // allocation has its own anonymous mapping; no bounded BSS pool.
        //
        // D1/D2 ownership contracts:
        // * AllocBuf returns a new zeroed owner or fail-stops; it does not
        //   consume another owner. A zero raw allocation is not a mapped empty
        //   owner.
        // * FreeBuf consumes exactly the supplied owner. The empty owner has no
        //   mapping; a live owner is unmapped. Source-level uses or borrows after
        //   consumption and double free are A2/A3 compile errors, not native
        //   test inputs.
        // * TryResizeBuf consumes the input owner and always returns the owner
        //   to use next. Success returns a new mapping with the common prefix
        //   copied and growth zeroed. Ordinary failure returns the original
        //   owner unchanged (length and payload included), so that returned
        //   owner remains usable; the consumed variable and its old borrows do
        //   not. Empty owners skip unmapping. Bad status is a checked trap;
        //   failure to roll back a replacement mapping is fail-stop.
        //
        // The caller-owned pool/region API has related but distinct ticket
        // rules: pool_alloc/region_alloc return a fresh generation ticket and
        // a successful pool_free/region_free retires that ticket; a failed
        // release leaves it live. region_resize returns the ticket to use next:
        // a ticket-changing resize invalidates the old ticket, while an
        // in-place resize retains it. Ordinary resize errors preserve the old
        // allocation. These integer tickets are not linear
        // OwnedBuf values; stale-ticket behavior is a runtime status contract,
        // not an A2/A3 compile-rejection form. The pool implementations live
        // in the catalog runtime; these comments record their ABI contract here.
        "__rt_owned_try_resize"=>{
            // rdi=valid old owner, rsi=requested words, rdx=status ptr, rcx=len.
            // No nested owning ADT, no nullable/error pointer: ALWAYS return an
            // owner. On ordinary failure it is the unchanged old allocation.
            // The input is consumed logically even when the returned pointer is
            // unchanged; callers must use only the returned owner.
            c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x8c],"bad_status");
            c.b(&[0x48,0x83,0xec,48,0x48,0x89,0x3c,0x24,0x48,0x89,0x74,0x24,8,0x48,0x89,0x54,0x24,16]);
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x8e],"invalid");
            c.b(&[0x48,0xb8]);c.b(&0x0fff_ffff_ffff_fffeu64.to_le_bytes());c.b(&[0x48,0x39,0xc6]);c.branch(&[0x0f,0x87],"overflow");
            c.b(&[0x48,0x8d,0x34,0xf5,8,0,0,0,0x31,0xff,0xba,3,0,0,0,0x41,0xba,0x22,0,0,0,0x49,0xc7,0xc0,0xff,0xff,0xff,0xff,0x45,0x31,0xc9]);
            c.b(&[0xb8,9,0,0,0,0x0f,0x05,0x48,0x3d,1,0xf0,0xff,0xff]);c.branch(&[0x0f,0x83],"failed");
            c.b(&[0x48,0x89,0x44,0x24,24,0x48,0x8b,0x4c,0x24,8,0x48,0x89,0x08]); // new header
            c.b(&[0x48,0x8b,0x34,0x24,0x48,0x3b,0x0e]);c.branch(&[0x0f,0x86],"copy");
            c.b(&[0x48,0x8b,0x0e]);c.label("copy");
            c.b(&[0x48,0x8d,0x78,8,0x48,0x83,0xc6,8,0xfc,0xf3,0x48,0xa5]);
            c.b(&[0x48,0x8b,0x3c,0x24,0x48,0x8b,0x07,0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"success");
            c.b(&[0x48,0x8d,0x34,0xc5,8,0,0,0,0xb8,11,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x89],"success");
            // Old munmap refused: rollback new mapping, keep original owner.
            c.b(&[0x48,0x89,0x44,0x24,32,0x48,0x8b,0x7c,0x24,24,0x48,0x8b,0x44,0x24,8,0x48,0x8d,0x34,0xc5,8,0,0,0,0xb8,11,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"fatal");
            c.b(&[0x48,0x8b,0x44,0x24,32]);c.branch(&[0xe9],"failed");
            c.label("success");c.b(&[0x48,0x8b,0x54,0x24,16,0x48,0xc7,0x02,0,0,0,0,0x48,0x8b,0x44,0x24,24]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"failed");
            c.label("overflow");c.b(&[0x48,0xc7,0xc0,0xb5,0xff,0xff,0xff]);
            c.label("failed");c.b(&[0x48,0x8b,0x54,0x24,16,0x48,0x89,0x02,0x48,0x8b,0x04,0x24]);
            c.label("return");c.b(&[0x48,0x83,0xc4,48,0xc3]);
            c.label("bad_status");c.b(&[0xbf,102,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("fatal");c.b(&[0xbf,103,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        }
        "__rt_owned_alloc"=>{
            // AllocBuf: fresh zeroed mapping, with no input owner to consume.
            // Raw SIR must not manufacture a mapped zero-count header, which
            // is reserved for the non-mapped empty-owner representation.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x8e],"fail");
            // rdi=words. Bound BEFORE (words+1)*8 and before touching memory.
            c.b(&[0x48,0xba]);c.b(&0x0fff_ffff_ffff_fffeu64.to_le_bytes());
            c.b(&[0x48,0x39,0xd7]);c.branch(&[0x0f,0x87],"fail");
            c.b(&[0x57,0x48,0x8d,0x34,0xfd,0x08,0,0,0]); // push count; rsi=8+count*8
            c.b(&[0x31,0xff,0xba,3,0,0,0,0x41,0xba,0x22,0,0,0,0x49,0xc7,0xc0,0xff,0xff,0xff,0xff,0x45,0x31,0xc9]);
            c.b(&[0xb8,9,0,0,0,0x0f,0x05,0x59]); // mmap; pop count (syscall kills rcx)
            c.b(&[0x48,0x3d,0x01,0xf0,0xff,0xff]);c.branch(&[0x0f,0x83],"fail");
            c.b(&[0x48,0x89,0x08,0xc3]); // publish header only after success
            c.label("fail");c.b(&[0xbf,103,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        }
        "__rt_owned_free"=>{
            // FreeBuf: consume this owner exactly once; stale owners and old
            // borrows are rejected by the frontend/verifier before emission.
            c.b(&[0x48,0x83,0x3f,0,0x75,1,0xc3]); // empty owner: no mapping to unmap
            // rdi=header; munmap rounds the original byte extent to OS pages.
            c.b(&[0x48,0x8b,0x07,0x48,0x8d,0x34,0xc5,0x08,0,0,0,0xb8,11,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"fail");c.b(&[0xc3]);
            c.label("fail");c.b(&[0xbf,103,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        }
        // Linux entry stack: argc, argv[argc], NULL, envp[], NULL.
        // Traverse the actual pointer vector; an unchecked index never directly
        // indexes outside envp. No libc environ or mutable environment cache.
        "__rt_host_env_count"=>{
            c.b(&[0x48,0x8b,0x0f,0x48,0x8d,0x54,0xcf,0x10,0x31,0xc0]);
            c.label("scan");c.b(&[0x48,0x83,0x3c,0xc2,0]);c.branch(&[0x0f,0x84],"done");
            c.b(&[0x48,0xff,0xc0]);c.branch(&[0xe9],"scan");c.label("done");c.b(&[0xc3]);
        }
        "__rt_host_env_at"=>{
            // rdi=index, rsi=original entry RSP; result=(rax,rdx).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"empty");
            c.b(&[0x48,0x8b,0x16,0x48,0x8d,0x74,0xd6,0x10]);
            c.label("entry");c.b(&[0x48,0x8b,0x06,0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"found");
            c.b(&[0x48,0xff,0xcf,0x48,0x83,0xc6,8]);c.branch(&[0xe9],"entry");
            c.label("found");c.b(&[0x31,0xd2]);
            c.label("length");c.b(&[0x80,0x3c,0x10,0]);c.branch(&[0x0f,0x84],"done");
            c.b(&[0x48,0xff,0xc2]);c.branch(&[0xe9],"length");
            c.label("empty");c.b(&[0x31,0xc0,0x31,0xd2]);c.label("done");c.b(&[0xc3]);
        }
        "__rt_host_arg_count"=>{c.b(&[0x48,0x8b,0x07,0xc3]);}
        // rdi=index, rsi=original Linux entry stack; result immutable (rax,rdx).
        "__rt_host_arg_at"=>{
            c.b(&[0x48,0x3b,0x3e]); // cmp rdi,[rsi] (unsigned catches negative index)
            c.branch(&[0x0f,0x83],"empty");
            c.b(&[0x48,0x8b,0x44,0xfe,0x08,0x31,0xd2]); // rax=argv[index]; len=0
            c.label("scan");c.b(&[0x80,0x3c,0x10,0x00]); // cmp byte [rax+rdx],0
            c.branch(&[0x0f,0x84],"done");c.b(&[0x48,0xff,0xc2]);c.branch(&[0xe9],"scan");
            c.label("empty");c.b(&[0x31,0xc0,0x31,0xd2]);
            c.label("done");c.b(&[0xc3]);
        }
        // rdi=path bytes, rsi=length, rdx=mode (0 read, 1 create/truncate,
        // 3 open/create for writing without truncating, as on Windows).
        // Copy to private stack, validating NUL/length before openat. Never
        // assumes a str slice has a trailing NUL. Linux raw -errno is returned.
        "__rt_host_create_new"|"__rt_host_open"|"__rt_host_chmod"|"__rt_host_mkdir"|"__rt_host_remove"|"__rt_host_open_dir"=>{
            c.b(&[0x48,0x81,0xec,0x08,0x10,0,0]); // sub rsp,4104
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            if name=="__rt_host_open" {
                // Map the full-width mode to openat flags. Mode 2 remains invalid.
                c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"flags"); // 0: O_RDONLY
                c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x84],"truncate");
                c.b(&[0x48,0x83,0xfa,3]);c.branch(&[0x0f,0x85],"invalid");
                c.b(&[0xba,0x41,0,0,0]);c.branch(&[0xe9],"flags"); // O_WRONLY | O_CREAT
                c.label("truncate");c.b(&[0xba,0x41,0x02,0,0]); // also O_TRUNC
                c.label("flags");
            } else if matches!(name,"__rt_host_chmod"|"__rt_host_mkdir"|"__rt_host_remove") {
                c.b(&[0x48,0x81,0xfa]);c.b(&(if name=="__rt_host_remove"{1u32}else{511u32}).to_le_bytes());c.branch(&[0x0f,0x87],"invalid");
            }
            c.b(&[0x31,0xc9]);c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid"); // reject interior NUL
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0x00]); // NUL terminate stack copy
            match name {
                "__rt_host_chmod"|"__rt_host_mkdir"=>{
                    c.b(&[0x48,0x89,0xe7,0x48,0x89,0xd6]);
                    c.label("mode");c.b(&[0xb8,if name=="__rt_host_chmod"{90}else{83},0,0,0,0x0f,0x05]);
                    if name=="__rt_host_chmod"{c.b(&[0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"mode");}
                }
                "__rt_host_remove"=>{
                    c.b(&[0x48,0xc1,0xe2,9,0x48,0x89,0xe6,0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff,0xb8,7,1,0,0,0x0f,0x05]);
                }
                _=>{
                    if name=="__rt_host_create_new"{c.b(&[0xba,0xc1,0,0x0a,0]);}
                    else if name=="__rt_host_open_dir"{c.b(&[0xba,0,0,9,0]);} // O_DIRECTORY | O_CLOEXEC
                    c.b(&[0x48,0x89,0xe6,0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff,0x41,0xba]);c.b(&(if name=="__rt_host_create_new"{384u32}else{420u32}).to_le_bytes());
                    c.label("open");c.b(&[0xb8,0x01,0x01,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"open");
                }
            }
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x08,0x10,0,0,0xc3]);
        }
        "__rt_host_rename_new"|"__rt_host_rename"=>{
            // Two checked string views, private NUL copies; no copy/unlink fallback.
            c.b(&[0x48,0x81,0xec,8,0x20,0,0,0x49,0x89,0xd0,0x49,0x89,0xc9]);
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x49,0x81,0xf9,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x31,0xc9]);c.label("old");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"old_done");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"old");
            c.label("old_done");c.b(&[0xc6,0x04,0x0c,0,0x31,0xc9]);
            c.label("new");c.b(&[0x4c,0x39,0xc9]);c.branch(&[0x0f,0x84],"new_done");
            c.b(&[0x41,0x0f,0xb6,0x04,0x08,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x84,0x0c,0,0x10,0,0,0x48,0xff,0xc1]);c.branch(&[0xe9],"new");
            c.label("new_done");c.b(&[0xc6,0x84,0x0c,0,0x10,0,0,0]);
            if name=="__rt_host_rename_new" {
                // renameat2(AT_FDCWD, old, AT_FDCWD, new, RENAME_NOREPLACE).
                c.b(&[0x48,0x89,0xe6,0x4c,0x8d,0x94,0x24,0,0x10,0,0,0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff,0x48,0xc7,0xc2,0x9c,0xff,0xff,0xff,0x41,0xb8,1,0,0,0,0xb8,0x3c,1,0,0,0x0f,0x05]);
            } else {c.b(&[0x48,0x89,0xe7,0x48,0x8d,0xb4,0x24,0,0x10,0,0,0xb8,82,0,0,0,0x0f,0x05]);}
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,8,0x20,0,0,0xc3]);
        }
        "__rt_host_seek"|"__rt_host_truncate"=>{
            // Reject wide/negative fds before Linux int truncation. Seek accepts
            // signed offsets; truncate accepts nonnegative signed lengths only.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            if name=="__rt_host_seek" {
                c.b(&[0x48,0x83,0xfa,2]);c.branch(&[0x0f,0x87],"invalid");
            }else{
                c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            }
            c.label("syscall");c.b(&[0xb8,if name=="__rt_host_seek"{8}else{77},0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"syscall");c.b(&[0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_fstat"=>{
            // fd=rdi, initialized output ptr=rsi,len=rdx. Private zeroed stat
            // commits exactly 144 bytes on success, nothing on syscall failure.
            c.b(&[0x48,0x81,0xec,0x98,0,0,0]);
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x81,0xfa,0x90,0,0,0]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x89,0xb4,0x24,0x90,0,0,0,0x49,0x89,0xf8]); // save ptr, fd
            c.b(&[0x48,0x89,0xe7,0x31,0xc0,0xb9,18,0,0,0,0xfc,0xf3,0x48,0xab]);
            c.b(&[0x4c,0x89,0xc7,0x48,0x89,0xe6]);
            c.label("stat");c.b(&[0xb8,5,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0xbc,0x24,0x90,0,0,0,0x48,0x89,0xe6,0xb9,18,0,0,0,0xf3,0x48,0xa5,0xb8,0x90,0,0,0]);
            c.branch(&[0xe9],"return");
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x98,0,0,0,0xc3]);
        }
        "__rt_host_lstat"=>{
            // rdi=path ptr, rsi=path len, rdx=out ptr, rcx=out len.
            // Private path[4096], zeroed struct stat[144], saved output pointer.
            // Commit bytes only after successful newfstatat(AT_SYMLINK_NOFOLLOW).
            c.b(&[0x48,0x81,0xec,0x98,0x10,0,0]); // 4248 bytes
            c.b(&[0x48,0x81,0xf9,0x90,0,0,0]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0x90,0x10,0,0,0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]); // rsi=path
            c.b(&[0x48,0x8d,0xbc,0x24,0,0x10,0,0,0x31,0xc0,0xb9,18,0,0,0,0xfc,0xf3,0x48,0xab]); // cld; rep stosq
            c.b(&[0x48,0x8d,0x94,0x24,0,0x10,0,0,0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff,0x41,0xba,0,1,0,0]);
            c.label("stat");c.b(&[0xb8,6,1,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat");
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0xbc,0x24,0x90,0x10,0,0,0x48,0x8d,0xb4,0x24,0,0x10,0,0,0xb9,18,0,0,0,0xf3,0x48,0xa5,0xb8,0x90,0,0,0]); // rep movsq; return 144
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x98,0x10,0,0,0xc3]);
        }
        "__rt_host_getcwd"=>{
            // rdi=caller buffer, rsi=capacity. The kernel writes the
            // NUL-terminated absolute path directly and returns the total
            // length including the NUL; it never truncates (ERANGE instead).
            // Capacity is checked locally to [2, PATH_MAX] before the syscall.
            // getcwd is a read-only query, so EINTR retries cannot duplicate
            // an effect.
            c.b(&[0x48,0x83,0xfe,0x02]);c.branch(&[0x0f,0x82],"short"); // capacity < 2
            c.b(&[0x48,0x81,0xfe,0x00,0x10,0,0]);c.branch(&[0x0f,0x87],"long"); // > PATH_MAX
            c.label("retry");
            c.b(&[0xb8,79,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry"); // getcwd; EINTR retry
            c.b(&[0xc3]);
            c.label("short");c.b(&[0x48,0xc7,0xc0,0xde,0xff,0xff,0xff]);c.branch(&[0xe9],"return"); // -ERANGE
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]); // -ENAMETOOLONG
            c.label("return");c.b(&[0xc3]);
        }
        "__rt_host_uname"=>{
            // rdi=caller buffer, rsi=capacity. The kernel writes the fixed
            // 390-byte struct utsname blindly, so capacity < 390 is rejected
            // locally before the syscall; larger buffers keep their tail.
            // uname is a read-only query, so EINTR retries are safe.
            c.b(&[0x48,0x81,0xfe,0x86,0x01,0,0]);c.branch(&[0x0f,0x82],"small"); // < 390
            c.label("retry");
            c.b(&[0xb8,63,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry"); // uname; EINTR retry
            c.b(&[0xc3]);
            c.label("small");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]); // -EINVAL
            c.b(&[0xc3]);
        }
        "__rt_host_readlink"=>{
            // rdi=path ptr, rsi=path len, rdx=out ptr, rcx=out len, r8=dirfd.
            // Private path[4096] plus saved output length; the kernel writes the
            // caller's buffer directly and never appends a NUL. readlinkat is a
            // read-only query, so EINTR retries cannot duplicate an effect.
            c.b(&[0x48,0x81,0xec,0x08,0x10,0,0]); // 4104 bytes
            c.b(&[0x49,0x83,0xf8,0x9c]);c.branch(&[0x0f,0x84],"dir_ok"); // -100 AT_FDCWD
            c.b(&[0x4d,0x85,0xc0]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x49,0x81,0xf8,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.label("dir_ok");
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // path <= 4095
            c.b(&[0x48,0x89,0x8c,0x24,0,0x10,0,0]); // save out len
            c.b(&[0x31,0xc9]);
            c.label("copy");
            c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid"); // interior NUL
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");
            c.b(&[0xc6,0x04,0x0c,0,0x4c,0x89,0xc7,0x48,0x89,0xe6,0x4c,0x8b,0x94,0x24,0,0x10,0,0]); // NUL; rdi=dirfd, rsi=path, r10=bufsiz
            c.label("retry");
            c.b(&[0xb8,0x0b,1,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"retry"); // readlinkat; EINTR retry
            c.b(&[0x48,0x81,0xc4,0x08,0x10,0,0,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x08,0x10,0,0,0xc3]);
        }
        "__rt_host_symlink"=>{
            // rdi=target ptr, rsi=target len, rdx=linkpath ptr, rcx=linkpath len,
            // r8=newdirfd. Private target[4096] and linkpath[4096] copies with
            // interior-NUL rejection. symlinkat mutates the directory entry, so
            // EINTR is never retried.
            c.b(&[0x48,0x81,0xec,0x08,0x20,0,0]); // 8208 bytes
            c.b(&[0x49,0x83,0xf8,0x9c]);c.branch(&[0x0f,0x84],"dir_ok");
            c.b(&[0x4d,0x85,0xc0]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x49,0x81,0xf8,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.label("dir_ok");
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x81,0xf9,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x45,0x31,0xc9]); // r9 = target counter
            c.label("tcopy");
            c.b(&[0x49,0x39,0xf1]);c.branch(&[0x0f,0x84],"tcopied");
            c.b(&[0x42,0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x42,0x88,0x04,0x0c,0x49,0xff,0xc1]);c.branch(&[0xe9],"tcopy");
            c.label("tcopied");
            c.b(&[0x42,0xc6,0x04,0x0c,0,0x45,0x31,0xd2]); // NUL; r10 = linkpath counter
            c.label("lcopy");
            c.b(&[0x49,0x39,0xca]);c.branch(&[0x0f,0x84],"lcopied");
            c.b(&[0x42,0x0f,0xb6,0x04,0x12,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x42,0x88,0x84,0x14,0,0x10,0,0,0x49,0xff,0xc2]);c.branch(&[0xe9],"lcopy");
            c.label("lcopied");
            c.b(&[0x42,0xc6,0x84,0x14,0,0x10,0,0,0,0x4c,0x89,0xc6,0x48,0x89,0xe7,0x48,0x8d,0x94,0x24,0,0x10,0,0]); // NUL; rsi=dirfd, rdi=target, rdx=linkpath
            c.b(&[0xb8,0x0a,1,0,0,0x0f,0x05]); // symlinkat; no EINTR retry
            c.b(&[0x48,0x81,0xc4,0x08,0x20,0,0,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x08,0x20,0,0,0xc3]);
        }
        "__rt_host_linkat"=>{
            // rdi=old ptr, rsi=old len, rdx=new ptr, rcx=new len, r8=olddirfd,
            // r9=newdirfd, r10=flags. The raw helper keeps the flag set closed:
            // only 0 and AT_SYMLINK_FOLLOW (1024) reach the kernel; anything
            // else (AT_EMPTY_PATH, combinations, -1, unknown bits) returns
            // local -EINVAL before any syscall. Both dirfds are validated;
            // private copies of both paths. Syscall arg4 (newpath) lives in r10
            // and flags move to r8. linkat mutates the directory entry, so EINTR
            // is never retried.
            c.b(&[0x48,0x81,0xec,0x18,0x20,0,0]); // 8216 bytes
            c.b(&[0x49,0x83,0xfa,0x00]);c.branch(&[0x0f,0x84],"fl_ok"); // flags == 0
            c.b(&[0x49,0x81,0xfa,0x00,0x04,0,0]);c.branch(&[0x0f,0x84],"fl_ok"); // == 1024
            c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return"); // -EINVAL
            c.label("fl_ok");
            c.b(&[0x49,0x83,0xf8,0x9c]);c.branch(&[0x0f,0x84],"od_ok");
            c.b(&[0x4d,0x85,0xc0]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x49,0x81,0xf8,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.label("od_ok");
            c.b(&[0x49,0x83,0xf9,0x9c]);c.branch(&[0x0f,0x84],"nd_ok");
            c.b(&[0x4d,0x85,0xc9]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x49,0x81,0xf9,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.label("nd_ok");
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x81,0xf9,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x8c,0x24,0,0x20,0,0,0x48,0x89,0x94,0x24,8,0x20,0,0]); // save new len/ptr
            c.b(&[0x31,0xc9]); // rcx = old counter
            c.label("ocopy");
            c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"ocopied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"ocopy");
            c.label("ocopied");
            c.b(&[0xc6,0x04,0x0c,0,0x48,0x8b,0x8c,0x24,0,0x20,0,0,0x48,0x8b,0x94,0x24,8,0x20,0,0]); // NUL; reload new len/ptr
            c.b(&[0x45,0x31,0xdb]); // r11 = new counter
            c.label("ncopy");
            c.b(&[0x49,0x39,0xcb]);c.branch(&[0x0f,0x84],"ncopied");
            c.b(&[0x42,0x0f,0xb6,0x04,0x1a,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x42,0x88,0x84,0x1c,0,0x10,0,0,0x49,0xff,0xc3]);c.branch(&[0xe9],"ncopy");
            c.label("ncopied");
            c.b(&[0x42,0xc6,0x84,0x1c,0,0x10,0,0,0]); // NUL
            c.b(&[0x4c,0x89,0xc7,0x48,0x89,0xe6,0x4c,0x89,0xca,0x4d,0x89,0xd0,0x4c,0x8d,0x94,0x24,0,0x10,0,0]); // rdi=olddirfd, rsi=old, rdx=newdirfd, r8=flags, r10=newpath
            c.b(&[0xb8,0x09,1,0,0,0x0f,0x05]); // linkat; no EINTR retry
            c.b(&[0x48,0x81,0xc4,0x18,0x20,0,0,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"return");
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x18,0x20,0,0,0xc3]);
        }
        "__rt_host_read_dir"=>{
            // fd, initialized byte view. Bound count before Linux u32 truncation.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0xfa,0,0,1,0]);c.branch(&[0x0f,0x87],"invalid");
            c.label("read");c.b(&[0xb8,217,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"read");c.b(&[0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        // fd=rdi, ptr=rsi, len=rdx, offset=rcx, count=r8.
        // Unsigned difference-based bounds check avoids offset+count overflow.
        "__rt_host_readv2"|"__rt_host_writev2"=>{
            // fd, first ptr/len, second ptr/len. Private kernel iovec[2].
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x83,0xec,40,0x48,0x89,0x34,0x24,0x48,0x89,0x54,0x24,8,0x48,0x89,0x4c,0x24,16,0x4c,0x89,0x44,0x24,24]);
            c.b(&[0x48,0x89,0xe6,0xba,2,0,0,0]);
            c.label("io");c.b(&[0xb8,if name=="__rt_host_readv2" {19} else {20},0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");
            c.b(&[0x48,0x83,0xc4,40,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_pread"|"__rt_host_pwrite"=>{
            // fd, slice ptr/len, offset, count, positioned file offset.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x4d,0x85,0xc9]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x39,0xd1]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x29,0xca,0x49,0x39,0xd0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x01,0xce,0x4c,0x89,0xc2,0x4d,0x89,0xca]);
            c.label("io");c.b(&[0xb8,if name=="__rt_host_pread" {17} else {18},0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");c.b(&[0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_preadv"|"__rt_host_pwritev"|"__rt_host_preadv2"|"__rt_host_pwritev2"=>{
            // rdi=fd, rsi/rdx = first ptr/len, rcx/r8 = second ptr/len,
            // r9 = file offset, r10 = RWF bits on the *2 pair. The kernel
            // takes the offset BY VALUE in r10, so the fd position never
            // changes (sendfile private-offset discipline). A private
            // iovec[2] lives on the stack; -EINTR restarts the whole
            // call (offset-based, nothing can be duplicated — same
            // contract as readv2/pread); short counts stay Ok(n) and 0
            // past EOF is a valid Ok(0).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x4d,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // file offset >= 0
            if name.ends_with("2") {
                // Conservative RWF subset: only bits 0..3 may appear; the
                // closed facade struct can never express anything else.
                c.b(&[0x4c,0x89,0xd0]); // rax = r10 (flags)
                c.b(&[0x48,0x81,0xe0,0xf0,0xff,0xff,0xff]); // and rax, ~15
                c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"bad");
            }
            c.b(&[0x48,0x83,0xec,0x20]); // sub rsp,32
            c.b(&[0x48,0x89,0x34,0x24]); // [rsp]=first ptr
            c.b(&[0x48,0x89,0x54,0x24,8]); // [rsp+8]=first len
            c.b(&[0x48,0x89,0x4c,0x24,16]); // [rsp+16]=second ptr
            c.b(&[0x4c,0x89,0x44,0x24,24]); // [rsp+24]=second len
            c.b(&[0x48,0x89,0xe6]); // rsi = iov
            c.b(&[0xba,2,0,0,0]); // rdx = iovcnt 2
            if name.ends_with("2") { c.b(&[0x4d,0x89,0xd0]); } // r8 = flags (from r10)
            c.b(&[0x4d,0x89,0xca]); // r10 = file offset (from r9)
            let nr=match name {"__rt_host_preadv"=>295,"__rt_host_pwritev"=>296,"__rt_host_preadv2"=>327,_=>328};
            c.label("io");c.b(&[0xb8,nr as u8,(nr>>8) as u8,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");
            c.b(&[0x48,0x83,0xc4,0x20,0xc3]); // add rsp,32; ret
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_splice"=>{
            // rdi=fd_in, rsi=input offset (-1 = advance the input
            // position, >=0 = private offset word), rdx=fd_out,
            // rcx=count, r8=flags. off_out is always NULL, so the
            // output position advances by n while the input position
            // follows only the explicit offset — the sendfile document.
            // No EINTR restart; short transfers stay Ok(n). A broken
            // destination raises SIGPIPE exactly like sendfile (no
            // facade disposition change).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xc9]);c.branch(&[0x0f,0x88],"bad"); // count >= 0
            c.b(&[0x4c,0x89,0xc0]);c.b(&[0x48,0x81,0xe0,0xf8,0xff,0xff,0xff]);c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"bad"); // flags subset {0..7}
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0xff]);c.branch(&[0x0f,0x8c],"bad"); // offset >= -1
            c.b(&[0x4d,0x89,0xc1]); // r9 = flags
            c.b(&[0x49,0x89,0xc8]); // r8 = count
            c.b(&[0x45,0x31,0xd2]); // r10 = 0 (off_out NULL)
            c.b(&[0x48,0x83,0xfe,0xff]);c.branch(&[0x0f,0x84],"advance"); // sentinel -1
            c.b(&[0x48,0x83,0xec,0x10]); // sub rsp,16
            c.b(&[0x48,0x89,0x34,0x24]); // private offset word
            c.b(&[0x48,0x89,0xe6]); // rsi = &offset
            c.b(&[0xb8,0x13,0x01,0,0,0x0f,0x05]); // splice(275)
            c.b(&[0x48,0x83,0xc4,0x10,0xc3]);
            c.label("advance");c.b(&[0x31,0xf6]); // rsi = NULL
            c.b(&[0xb8,0x13,0x01,0,0,0x0f,0x05,0xc3]);
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_vmsplice"=>{
            // rdi=fd, rsi=caller bytes, rdx=len, rcx=flags (NONBLOCK=2,
            // GIFT=8 only). Private iovec[1]; the kernel READS the
            // caller buffer. No EINTR restart — a pipe write wait is a
            // blocking transfer under the flock contract.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x89,0xc8]);c.b(&[0x48,0x81,0xe0,0xf5,0xff,0xff,0xff]);c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"bad"); // flags subset {2,8}
            c.b(&[0x48,0x83,0xec,0x10]); // sub rsp,16
            c.b(&[0x48,0x89,0x34,0x24]); // [rsp]=ptr
            c.b(&[0x48,0x89,0x54,0x24,8]); // [rsp+8]=len
            c.b(&[0x48,0x89,0xe6]); // rsi = iov
            c.b(&[0xba,1,0,0,0]); // rdx = 1
            c.b(&[0x49,0x89,0xca]); // r10 = flags
            c.b(&[0xb8,0x16,0x01,0,0,0x0f,0x05]); // vmsplice(278)
            c.b(&[0x48,0x83,0xc4,0x10,0xc3]);
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_tee"=>{
            // rdi=fd_in, rsi=fd_out, rdx=count, rcx=flags (NONBLOCK=2,
            // MORE=4). Pipe-to-pipe copy that never consumes the source.
            // No EINTR restart.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"badfd");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"bad"); // count >= 0
            c.b(&[0x48,0x89,0xc8]);c.b(&[0x48,0x81,0xe0,0xf9,0xff,0xff,0xff]);c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"bad"); // flags subset {2,4}
            c.b(&[0x49,0x89,0xca]); // r10 = flags
            c.b(&[0xb8,0x14,0x01,0,0,0x0f,0x05,0xc3]); // tee(276)
            c.label("bad");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_read"|"__rt_host_write"=>{
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            c.b(&[0x48,0x39,0xd1]);c.branch(&[0x0f,0x87],"invalid"); // offset <= len
            c.b(&[0x48,0x29,0xca,0x49,0x39,0xd0]);c.branch(&[0x0f,0x87],"invalid"); // count <= len-offset
            c.b(&[0x48,0x01,0xce,0x4c,0x89,0xc2]);
            // Issue zero-count read/write too: Linux still validates the FD,
            // so an invalid descriptor is never reported as a successful no-op.
            c.label("io");c.b(&[0xb8,u8::from(name=="__rt_host_write"),0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");c.b(&[0xc3]);
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_host_read_byte"|"__rt_host_write_byte"|"__rt_host_close"=>{
            // Reject negative or >INT_MAX fds BEFORE syscall's int truncation.
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"badfd");
            if name=="__rt_host_close" {
                // Do NOT retry close on EINTR (Linux already releases fd).
                c.b(&[0xb8,3,0,0,0,0x0f,0x05,0xc3]);
            }else{
                let write=name=="__rt_host_write_byte";
                if write {c.b(&[0x48,0x81,0xfe,0xff,0,0,0]);c.branch(&[0x0f,0x87],"invalid");}
                c.b(&[0x48,0x83,0xec,8]);
                if write {c.b(&[0x40,0x88,0x34,0x24]);} // private byte = sil
                c.b(&[0x48,0x89,0xe6,0xba,1,0,0,0]);
                c.label("io");c.b(&[0xb8,u8::from(write),0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io");
                c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
                if write {
                    // A zero-byte write is EIO, not success; one byte => 0.
                    c.b(&[0x48,0x83,0xf8,1]);c.branch(&[0x0f,0x85],"short");c.b(&[0x31,0xc0]);c.branch(&[0xe9],"return");
                    c.label("short");c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]);
                }else{
                    c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"eof");c.b(&[0x0f,0xb6,0x04,0x24]);c.branch(&[0xe9],"return");
                    c.label("eof");c.b(&[0xb8,0,1,0,0]); // 256: distinct from every byte and -errno
                }
                c.label("return");c.b(&[0x48,0x83,0xc4,8,0xc3]);
            }
            c.label("badfd");c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff,0xc3]);
            if name=="__rt_host_write_byte" {c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);}
        }
        // ===== Stage-14: typed path metadata and filesystem state =====
        // Shared path-copy prologue contract (statx/fstatat/access/faccessat/
        // faccessat2/fchmodat/fchownat/lchown/mkdirat/truncate_path/statfs):
        // rdi = path pointer, rsi = path length. The path is copied into
        // private stack storage with interior-NUL rejection and a forced
        // trailing NUL before any syscall, so a forged slice can never
        // expose caller memory to the kernel. Private staging is zeroed
        // wholly before the syscall and copied to the caller only after
        // rax >= 0 with the exact expected record size returned.
        // and a forced trailing NUL before any syscall, so a forged slice
        // can never expose caller memory to the kernel. Private staging is
        // zeroed wholly before the syscall and copied to the caller only
        // after rax >= 0 with the exact expected record size returned.
        "__rt_host_statx" => {
            // rdi=path, rsi=path len, rdx=out, rcx=out len (==256), r8=flags,
            // r9=mask. statx syscall ABI: rdi=AT_FDCWD, rsi=path, rdx=flags,
            // r10=mask, r8=buf. Queries retry EINTR; the staging copy runs
            // only after a successful syscall.
            c.b(&[0x48,0x81,0xec,0x20,0x11,0,0]); // sub rsp,0x1120
            c.b(&[0x48,0x81,0xf9,0,1,0,0]);c.branch(&[0x0f,0x85],"invalid"); // out len == 256
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long"); // path <= 4095
            c.b(&[0x48,0x89,0x94,0x24,0,0x11,0,0,0x48,0x89,0x8c,0x24,8,0x11,0,0,0x4c,0x89,0x84,0x24,0x10,0x11,0,0,0x4c,0x89,0x8c,0x24,0x18,0x11,0,0]); // save out/flags/mask
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]); // NUL; rsi=path
            c.b(&[0x48,0x8d,0xbc,0x24,0,0x10,0,0,0x31,0xc0,0xb9,0x20,0,0,0,0xfc,0xf3,0x48,0xab]); // zero256-byte staging
            c.b(&[0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff]); // rdi = AT_FDCWD
            c.b(&[0x48,0x8b,0x94,0x24,0x10,0x11,0,0]); // rdx = flags
            c.b(&[0x4c,0x8b,0x94,0x24,0x18,0x11,0,0]); // r10 = mask
            c.b(&[0x4c,0x8d,0x84,0x24,0,0x10,0,0]); // r8 = staging
            c.label("stat");c.b(&[0xb8,0x4c,0x01,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // statx332; EINTR retry
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x11,0,0,0x48,0x8d,0xb4,0x24,0,0x10,0,0,0xb9,0x20,0,0,0,0xf3,0x48,0xa5]); // copy out on success
            c.b(&[0xb8,0,1,0,0]);c.branch(&[0xe9],"return"); // return256
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x20,0x11,0,0,0xc3]);
        }

        "__rt_host_fstatat" => {
            // rdi=path, rsi=path len, rdx=out, rcx=out len (==144), r8=flags
            // (0 or AT_SYMLINK_NOFOLLOW). newfstatat via AT_FDCWD; queries
            // retry EINTR; copy-out only after success.
            c.b(&[0x48,0x81,0xec,0xa8,0x10,0,0]); // sub rsp,0x10a8
            c.b(&[0x48,0x81,0xf9,0x90,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // out len ==144
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0x90,0x10,0,0,0x48,0x89,0x8c,0x24,0x98,0x10,0,0,0x4c,0x89,0x84,0x24,0xa0,0x10,0,0]); // save out/flags
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8d,0xbc,0x24,0,0x10,0,0,0x31,0xc0,0xb9,0x12,0,0,0,0xfc,0xf3,0x48,0xab]); // zero144-byte staging
            c.b(&[0x48,0xc7,0xc7,0x9c,0xff,0xff,0xff]); // AT_FDCWD
            c.b(&[0x48,0x8d,0x94,0x24,0,0x10,0,0]); // rdx = private staging (statbuf)
            c.b(&[0x4c,0x8b,0x94,0x24,0xa0,0x10,0,0]); // r10 = flags
            c.label("stat");c.b(&[0xb8,6,1,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // newfstatat262; EINTR retry
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0xbc,0x24,0x90,0x10,0,0,0x48,0x8d,0xb4,0x24,0,0x10,0,0,0xb9,0x12,0,0,0,0xf3,0x48,0xa5]);
            c.b(&[0xb8,0x90,0,0,0]);c.branch(&[0xe9],"return"); // return144
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0xa8,0x10,0,0,0xc3]);
        }

        "__rt_host_access" => {
            // rdi=path, rsi=path len, rdx=mode (prevalidated0..7 by the
            // facade). access(2) takes no dirfd: rdi=path, rsi=mode.
            // Queries retry EINTR.
            c.b(&[0x48,0x81,0xec,8,0x10,0,0]); // sub rsp,0x1008
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0]); // save mode
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x89,0xe7,0x48,0x8b,0xb4,0x24,0,0x10,0,0]); // access(2) has no dirfd: rdi=path, rsi=mode
            c.label("stat");c.b(&[0xb8,0x15,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // access21; EINTR retry
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,8,0x10,0,0,0xc3]);
        }

        "__rt_host_faccessat" => {
            // rdi=path, rsi=path len, rdx=dirfd, rcx=mode (0..7), r8=flags
            // (prevalidated closed subset). faccessat ABI: rdi=dirfd, rsi=path,
            // rdx=mode, r10=flags. Queries retry EINTR.
            c.b(&[0x48,0x81,0xec,0x18,0x10,0,0]); // sub rsp,0x1018
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0,0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // save dirfd/mode/flags
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x10,0,0,0x48,0x8b,0x94,0x24,8,0x10,0,0,0x4c,0x8b,0x94,0x24,0x10,0x10,0,0]); // rdi=dirfd; rdx=mode; r10=flags
            c.label("stat");c.b(&[0xb8,0x0d,0x01,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // faccessat269; EINTR retry
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x18,0x10,0,0,0xc3]);
        }

        "__rt_host_statfs" => {
            // rdi=path, rsi=path len, rdx=out, rcx=out len (==120).
            // statfs(2) takes no dirfd: rdi=path, rsi=buf. Queries retry
            // EINTR; copy-out only after success.
            c.b(&[0x48,0x81,0xec,0x88,0x10,0,0]); // sub rsp,0x1088
            c.b(&[0x48,0x81,0xf9,0x78,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // out len ==120
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0x78,0x10,0,0,0x48,0x89,0x8c,0x24,0x80,0x10,0,0]); // save out
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8d,0xbc,0x24,0,0x10,0,0,0x31,0xc0,0xb9,0x0f,0,0,0,0xfc,0xf3,0x48,0xab]); // zero120-byte staging
            c.b(&[0x48,0x89,0xe7]); // rdi = private path
            c.b(&[0x48,0x8d,0xb4,0x24,0,0x10,0,0]); // rsi = private staging (buf)
            c.label("stat");c.b(&[0xb8,0x89,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // statfs137; EINTR retry
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0xbc,0x24,0x78,0x10,0,0,0x48,0x8d,0xb4,0x24,0,0x10,0,0,0xb9,0x0f,0,0,0,0xf3,0x48,0xa5]);
            c.b(&[0xb8,0x78,0,0,0]);c.branch(&[0xe9],"return"); // return120
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x88,0x10,0,0,0xc3]);
        }

        "__rt_host_fstatfs" => {
            // rdi=fd, rsi=out, rdx=out len (==120). Private staging is
            // zeroed wholly, the syscall writes there, and the record is
            // copied out only after success. Queries retry EINTR.
            c.b(&[0x48,0x81,0xec,0x90,0,0,0]); // sub rsp,0x90
            c.b(&[0x48,0x81,0xfa,0x78,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // out len ==120
            c.b(&[0x48,0x89,0x74,0x24,0x78,0x48,0x89,0x94,0x24,0x80,0,0,0,0x48,0x89,0xbc,0x24,0x88,0,0,0]); // save out/fd
            c.b(&[0x48,0x8d,0x3c,0x24,0x31,0xc0,0xb9,0x0f,0,0,0,0xfc,0xf3,0x48,0xab]); // zero staging
            c.b(&[0x48,0x8b,0xbc,0x24,0x88,0,0,0,0x48,0x8d,0x34,0x24]); // rdi=fd; rsi=staging
            c.label("stat");c.b(&[0xb8,0x8a,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // fstatfs138; EINTR retry
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"return");
            c.b(&[0x48,0x8b,0x7c,0x24,0x78,0x48,0x8d,0x34,0x24,0xb9,0x0f,0,0,0,0xf3,0x48,0xa5]); // copy out
            c.b(&[0xb8,0x78,0,0,0]);c.branch(&[0xe9],"return"); // return120
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x90,0,0,0,0xc3]);
        }

        "__rt_host_fchmod" => {
            // rdi=fd, rsi=mode (prevalidated0..0o7777). No EINTR restart.
            c.b(&[0xb8,0x5b,0,0,0,0x0f,0x05,0xc3]); // fchmod91
        }

        "__rt_host_fchown" => {
            // rdi=fd, rsi=uid, rdx=gid (-1 keeps each id). No EINTR restart;
            // kernel EPERM/ESRCH surface unchanged.
            c.b(&[0xb8,0x5d,0,0,0,0x0f,0x05,0xc3]); // fchown93
        }
        "__rt_host_faccessat2" => {
            // rdi=path, rsi=path len, rdx=dirfd, rcx=mode (0..7), r8=flags
            // (prevalidated closed subset). faccessat2 ABI: rdi=dirfd, rsi=path,
            // rdx=mode, r10=flags. Queries retry EINTR; the kernel evaluates
            // the flag word itself (no faccessat(2) unknown-bit quirk).
            c.b(&[0x48,0x81,0xec,0x18,0x10,0,0]); // sub rsp,0x1018
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0,0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // save dirfd/mode/flags
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x10,0,0,0x48,0x8b,0x94,0x24,8,0x10,0,0,0x4c,0x8b,0x94,0x24,0x10,0x10,0,0]); // rdi=dirfd; rdx=mode; r10=flags
            c.label("stat");c.b(&[0xb8,0xb7,0x01,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"stat"); // faccessat2 439; EINTR retry
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x18,0x10,0,0,0xc3]);
        }
        "__rt_host_fchmodat" => {
            // rdi=path, rsi=path len, rdx=dirfd, rcx=mode (0..0o7777), r8=flags
            // (0 or AT_SYMLINK_NOFOLLOW). fchmodat ABI: rdi=dirfd, rsi=path,
            // rdx=mode, r10=flags. Mutation: EINTR surfaces, no restart.
            c.b(&[0x48,0x81,0xec,0x18,0x10,0,0]); // sub rsp,0x1018
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0,0x4c,0x89,0x84,0x24,0x10,0x10,0,0]); // save dirfd/mode/flags
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x10,0,0,0x48,0x8b,0x94,0x24,8,0x10,0,0,0x4c,0x8b,0x94,0x24,0x10,0x10,0,0]); // rdi=dirfd; rdx=mode; r10=flags
            c.label("stat");c.b(&[0xb8,0x0c,0x01,0,0,0x0f,0x05]); // fchmodat 268; no EINTR restart
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x18,0x10,0,0,0xc3]);
        }
        "__rt_host_fchownat" => {
            // rdi=path, rsi=path len, rdx=dirfd, rcx=uid, r8=gid, r9=flags.
            // fchownat ABI: rdi=dirfd, rsi=path, rdx=uid, r10=gid, r8=flags.
            // -1 keeps each id; mutation: EINTR surfaces, no restart.
            c.b(&[0x48,0x81,0xec,0x28,0x10,0,0]); // sub rsp,0x1028
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0,0x4c,0x89,0x84,0x24,0x10,0x10,0,0,0x4c,0x89,0x8c,0x24,0x18,0x10,0,0]); // save dirfd/uid/gid/flags
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x10,0,0,0x48,0x8b,0x94,0x24,8,0x10,0,0,0x4c,0x8b,0x94,0x24,0x10,0x10,0,0,0x4c,0x8b,0x84,0x24,0x18,0x10,0,0]); // rdi=dirfd; rdx=uid; r10=gid; r8=flags
            c.label("stat");c.b(&[0xb8,0x04,0x01,0,0,0x0f,0x05]); // fchownat 260; no EINTR restart
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x28,0x10,0,0,0xc3]);
        }
        "__rt_host_lchown" => {
            // rdi=path, rsi=path len, rdx=uid, rcx=gid (-1 keeps each id).
            // lchown ABI: rdi=path, rsi=uid, rdx=gid. No EINTR restart.
            c.b(&[0x48,0x81,0xec,0x10,0x10,0,0]); // sub rsp,0x1010
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0]); // save uid/gid
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x89,0xe7,0x48,0x8b,0xb4,0x24,0,0x10,0,0,0x48,0x8b,0x94,0x24,8,0x10,0,0]); // rdi=path; rsi=uid; rdx=gid
            c.label("stat");c.b(&[0xb8,0x5e,0,0,0,0x0f,0x05]); // lchown 94; no EINTR restart
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x10,0x10,0,0,0xc3]);
        }
        "__rt_host_mkdirat" => {
            // rdi=path, rsi=path len, rdx=dirfd, rcx=mode (0..0o7777).
            // mkdirat ABI: rdi=dirfd, rsi=path, rdx=mode. No EINTR restart.
            c.b(&[0x48,0x81,0xec,0x10,0x10,0,0]); // sub rsp,0x1010
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0,0x48,0x89,0x8c,0x24,8,0x10,0,0]); // save dirfd/mode
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x8b,0xbc,0x24,0,0x10,0,0,0x48,0x89,0xe6,0x48,0x8b,0x94,0x24,8,0x10,0,0]); // rdi=dirfd; rsi=path; rdx=mode
            c.label("stat");c.b(&[0xb8,0x02,0x01,0,0,0x0f,0x05]); // mkdirat 258; no EINTR restart
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,0x10,0x10,0,0,0xc3]);
        }
        "__rt_host_truncate_path" => {
            // rdi=path, rsi=path len, rdx=length (>=0, prevalidated).
            // truncate ABI: rdi=path, rsi=length. No EINTR restart.
            c.b(&[0x48,0x81,0xec,8,0x10,0,0]); // sub rsp,0x1008
            c.b(&[0x48,0x81,0xfe,0xff,0x0f,0,0]);c.branch(&[0x0f,0x87],"long");
            c.b(&[0x48,0x89,0x94,0x24,0,0x10,0,0]); // save length
            c.b(&[0x31,0xc9]);
            c.label("copy");c.b(&[0x48,0x39,0xf1]);c.branch(&[0x0f,0x84],"copied");
            c.b(&[0x0f,0xb6,0x04,0x0f,0x84,0xc0]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x88,0x04,0x0c,0x48,0xff,0xc1]);c.branch(&[0xe9],"copy");
            c.label("copied");c.b(&[0xc6,0x04,0x0c,0,0x48,0x89,0xe6]);
            c.b(&[0x48,0x89,0xe7,0x48,0x8b,0xb4,0x24,0,0x10,0,0]); // rdi=path; rsi=length
            c.label("stat");c.b(&[0xb8,0x4c,0,0,0,0x0f,0x05]); // truncate 76; no EINTR restart
            c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);
            c.label("long");c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]);
            c.label("return");c.b(&[0x48,0x81,0xc4,8,0x10,0,0,0xc3]);
        }

        // ---------------- Stage 14: signals, pselect, waitid, sched setters ----------------
        "__rt_host_sigprocmask"=>{
            // rdi=closed how (0..2), rsi=mask bits, rdx=caller old-mask
            // buffer, rcx=capacity (exactly 8). The kernel's return value
            // is only status; the previous mask is copied out through rdx.
            // No EINTR path exists for this call.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid"); // test rdi,rdi; js
            c.b(&[0x48,0x83,0xff,2]);c.branch(&[0x0f,0x87],"invalid"); // cmp rdi,2; ja
            c.b(&[0x48,0x83,0xf9,8]);c.branch(&[0x0f,0x85],"invalid"); // cmp rcx,8; jne
            c.b(&[0x48,0x83,0xec,8,0x48,0x89,0x34,0x24]); // sub rsp,8; mov [rsp],rsi
            c.b(&[0x48,0x89,0xe6]); // mov rsi,rsp (set*)
            c.b(&[0x49,0xc7,0xc2,8,0,0,0]); // mov r10,8 (sigsetsize)
            c.b(&[0xb8,14,0,0,0,0x0f,0x05]); // rt_sigprocmask
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sigpending"=>{
            // rdi=caller buffer, capacity in rsi (exactly 8); rdi already
            // is the kernel's uset pointer. No EINTR path exists.
            c.b(&[0x48,0x83,0xfe,8]);c.branch(&[0x0f,0x85],"invalid"); // cmp rsi,8; jne
            c.b(&[0xb8,127,0,0,0,0x0f,0x05,0xc3]); // rt_sigpending
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sigsuspend"=>{
            // rdi=mask bits. The kernel replaces the mask for the duration
            // of the suspension and reports the interrupting delivery as
            // -EINTR — the facade maps that to Ok(0). Never restarted.
            c.b(&[0x48,0x83,0xec,8,0x48,0x89,0x3c,0x24]); // sub rsp,8; mov [rsp],rdi
            c.b(&[0x48,0x8d,0x3c,0x24]); // lea rdi,[rsp]
            c.b(&[0x48,0xc7,0xc6,8,0,0,0]); // mov rsi,8
            c.b(&[0xb8,130,0,0,0,0x0f,0x05]); // rt_sigsuspend
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
        }
        "__rt_host_sigtimedwait"=>{
            // rdi=mask bits, rsi=seconds [0,INT_MAX], rdx=nanoseconds
            // [0,1e9). Private {set, timespec, siginfo} on the stack; the
            // siginfo is never read by the facade (only the returned signal
            // number crosses the wrapper). -EAGAIN is the timeout, EINTR
            // is surfaced without restart.
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // test rsi,rsi; js
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // <=INT_MAX
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid"); // test rdx,rdx; js
            c.b(&[0x48,0x81,0xfa,0x00,0xca,0x9a,0x3b]);c.branch(&[0x0f,0x83],"invalid"); // <1e9
            c.b(&[0x48,0x81,0xec,0xa0,0,0,0]); // sub rsp,160
            c.b(&[0x48,0x89,0x3c,0x24]); // [rsp]=set bits
            c.b(&[0x48,0x89,0x74,0x24,8,0x48,0x89,0x54,0x24,16]); // sec, nsec
            c.b(&[0x48,0x8d,0x3c,0x24]); // lea rdi,[rsp] (set*)
            // rt_sigtimedwait ABI: rdi=uthese, rsi=uinfo, rdx=uts, r10=size.
            // The timeout lives in arg3 (rdx), the siginfo out-buffer in arg2
            // (rsi); swapping them makes the kernel parse the uninitialized
            // siginfo slot as the timespec and sleep for a garbage duration.
            c.b(&[0x48,0x8d,0x74,0x24,24]); // lea rsi,[rsp+24] (info* → syscall arg2)
            c.b(&[0x48,0x8d,0x54,0x24,8]); // lea rdx,[rsp+8] (timeout* → syscall arg3)
            c.b(&[0x49,0xc7,0xc2,8,0,0,0]); // mov r10,8
            c.b(&[0xb8,128,0,0,0,0x0f,0x05]); // rt_sigtimedwait
            c.b(&[0x48,0x81,0xc4,0xa0,0,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sigqueue"=>{
            // rdi=pid (1..INT_MAX), rsi=signal (1..64), rdx=value. The
            // helper stages a private siginfo with si_signo, si_code =
            // SI_QUEUE (-1), si_pid = getpid(), si_uid = getuid() and the
            // value; both identity words come from real syscalls so a
            // fabricated record never impersonates another sender. Never
            // retried after EINTR: delivery may already have happened.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x83,0xfe,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x89,0xf8,0x49,0x89,0xf1,0x49,0x89,0xd2]); // r8=pid, r9=sig, r10=value
            c.b(&[0x48,0x81,0xec,0x80,0,0,0]); // sub rsp,128
            c.b(&[0x31,0xc0,0xb9,16,0,0,0,0x48,0x89,0xe7,0xfc,0xf3,0x48,0xab]); // zero16 qwords =128B siginfo (32 would smash past the frame)
            c.b(&[0x44,0x89,0x4c,0x24,0]); // si_signo = sig
            c.b(&[0xc7,0x44,0x24,8,0xff,0xff,0xff,0xff]); // si_code = SI_QUEUE
            c.b(&[0x4c,0x89,0x54,0x24,24]); // si_value
            c.b(&[0xb8,110,0,0,0,0x0f,0x05]); // getpid
            c.b(&[0x89,0x44,0x24,16]); // si_pid
            c.b(&[0xb8,102,0,0,0,0x0f,0x05]); // getuid
            c.b(&[0x89,0x44,0x24,20]); // si_uid
            c.b(&[0x4c,0x89,0xc7,0x4c,0x89,0xce]); // rdi=pid (r8), rsi=sig (r9)
            c.b(&[0x48,0x8d,0x14,0x24]); // lea rdx,[rsp] (info*)
            c.b(&[0x49,0xc7,0xc2,8,0,0,0]); // mov r10,8 (sigsetsize)
            c.b(&[0xb8,129,0,0,0,0x0f,0x05]); // rt_sigqueueinfo
            c.b(&[0x48,0x81,0xc4,0x80,0,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_tgsigqueue"=>{
            // rdi=tgid, rsi=tid (both 1..INT_MAX), rdx=signal (1..64),
            // rcx=value. Same private siginfo staging as sigqueue; the
            // kernel resolves tid against tgid (-ESRCH on mismatch).
            // Never retried after EINTR.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x83,0xfa,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x89,0xf8,0x49,0x89,0xf1,0x49,0x89,0xd2,0x49,0x89,0xcb]); // r8=tgid, r9=tid, r10=sig, r11=value
            c.b(&[0x48,0x81,0xec,0x80,0,0,0]); // sub rsp,128
            c.b(&[0x31,0xc0,0xb9,16,0,0,0,0x48,0x89,0xe7,0xfc,0xf3,0x48,0xab]); // zero16 qwords =128B siginfo (32 would smash past the frame)
            c.b(&[0x44,0x89,0x54,0x24,0]); // si_signo = sig
            c.b(&[0xc7,0x44,0x24,8,0xff,0xff,0xff,0xff]); // si_code = SI_QUEUE
            c.b(&[0x4c,0x89,0x5c,0x24,24]); // si_value
            c.b(&[0xb8,110,0,0,0,0x0f,0x05]); // getpid
            c.b(&[0x89,0x44,0x24,16]); // si_pid
            c.b(&[0xb8,102,0,0,0,0x0f,0x05]); // getuid
            c.b(&[0x89,0x44,0x24,20]); // si_uid
            c.b(&[0x4c,0x89,0xc7,0x4c,0x89,0xce,0x4c,0x89,0xd2]); // rdi=tgid (r8), rsi=tid (r9), rdx=sig (r10)
            c.b(&[0x4c,0x8d,0x14,0x24]); // lea r10,[rsp] (uinfo = syscall arg4; rcx is clobbered by syscall)
            c.b(&[0xb8,0x29,1,0,0,0x0f,0x05]); // rt_tgsigqueueinfo (297 = 0x129)
            c.b(&[0x48,0x81,0xc4,0x80,0,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_signalfd"=>{
            // rdi=mask bits, rsi=closed flags {SFD_NONBLOCK, SFD_CLOEXEC|
            // SFD_NONBLOCK} only; fd is hard-wired -1 (new descriptor).
            c.b(&[0x48,0x81,0xfe,0x00,0x00,0x08,0]);c.branch(&[0x0f,0x84],"flags_ok"); // ==SFD_CLOEXEC (0x80000)
            c.b(&[0x48,0x81,0xfe,0x00,0x08,0x08,0]);c.branch(&[0x0f,0x85],"invalid"); // !=SFD_CLOEXEC|SFD_NONBLOCK (0x80800)
            c.label("flags_ok");
            c.b(&[0x48,0x83,0xec,8,0x48,0x89,0x3c,0x24]); // sub rsp,8; mov [rsp],rdi
            c.b(&[0x49,0x89,0xf2]); // mov r10,rsi (flags)
            c.b(&[0x48,0xc7,0xc7,0xff,0xff,0xff,0xff]); // mov rdi,-1
            c.b(&[0x48,0x89,0xe6]); // mov rsi,rsp (mask*)
            c.b(&[0x48,0xc7,0xc2,8,0,0,0]); // mov rdx,8
            c.b(&[0xb8,0x21,1,0,0,0x0f,0x05]); // signalfd4 (289 = 0x121)
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_tgkill"=>{
            // rdi=tgid, rsi=tid (both 1..INT_MAX), rdx=signal (1..64).
            // Kernel-side credential and existence checks surface -EPERM /
            // -ESRCH unchanged; never retried after EINTR.
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x83,0xfa,64]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0xb8,234,0,0,0,0x0f,0x05,0xc3]); // tgkill
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_pselect"=>{
            // rdi=416-byte staging record, rsi=capacity (exactly 416),
            // rdx=nfds (0..1024). The record carries timeout seconds
            // (-1 = infinite), nanoseconds, mask bits, the change flag and
            // the three fd_sets at +32/+160/+288. The kernel copies the
            // ready sets back into the same buffer. EINTR is never
            // restarted: the interrupted wait is itself the event.
            c.b(&[0x48,0x81,0xfe,0xa0,1,0,0]);c.branch(&[0x0f,0x85],"invalid"); // cmp rsi,416
            c.b(&[0x48,0x81,0xfa,0,4,0,0]);c.branch(&[0x0f,0x87],"invalid"); // cmp rdx,1024
            c.b(&[0x48,0x83,0xec,48]); // sub rsp,48
            c.b(&[0x48,0x89,0x54,0x24,40]); // save nfds
            c.b(&[0x48,0x8b,0x07]); // rax = timeout seconds
            c.b(&[0x48,0x83,0xf8,0xff]);c.branch(&[0x0f,0x84],"infinite"); // == -1
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"invalid"); // js
            c.b(&[0x48,0x81,0xf8,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid"); // <=INT_MAX
            c.b(&[0x48,0x89,0x04,0x24]); // [rsp]=sec
            c.b(&[0x48,0x8b,0x47,8,0x48,0x89,0x44,0x24,8]); // [rsp+8]=nsec
            c.b(&[0x4c,0x8d,0x04,0x24]); // lea r8,[rsp] (timeout*)
            c.branch(&[0xe9],"mask_part");
            c.label("infinite");
            c.b(&[0x45,0x31,0xc0]); // xor r8d,r8d (NULL timeout)
            c.label("mask_part");
            c.b(&[0x80,0x7f,24,0]);c.branch(&[0x0f,0x84],"no_mask"); // change flag
            c.b(&[0x48,0x8b,0x47,16,0x48,0x89,0x44,0x24,16]); // [rsp+16]=mask bits
            c.b(&[0x48,0x8d,0x44,0x24,16,0x48,0x89,0x44,0x24,24]); // [rsp+24]=&bits
            c.b(&[0x48,0xc7,0x44,0x24,32,8,0,0,0]); // [rsp+32]=sizemask8
            c.b(&[0x4c,0x8d,0x4c,0x24,24]); // lea r9,[rsp+24] (mask-or-null*)
            c.branch(&[0xe9],"sets");
            c.label("no_mask");
            c.b(&[0x45,0x31,0xc9]); // xor r9d,r9d
            c.label("sets");
            c.b(&[0x48,0x8d,0x77,32]); // lea rsi,[rdi+32] (readfds)
            c.b(&[0x48,0x8d,0x97,0xa0,0,0,0]); // lea rdx,[rdi+160] (writefds)
            c.b(&[0x4c,0x8d,0x97,0x20,1,0,0]); // lea r10,[rdi+288] (exceptfds; syscall arg4 lives in r10)
            c.b(&[0x8b,0x7c,0x24,40]); // mov edi,nfds
            c.b(&[0xb8,0x0e,1,0,0,0x0f,0x05]); // pselect6 (270)
            c.b(&[0x48,0x83,0xc4,48,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_waitid"=>{
            // rdi=idtype (closed 0..2), rsi=id (0..INT_MAX), rdx=options,
            // rcx=caller siginfo buffer, r8=capacity (exactly 128). The
            // helper swaps options/infop into the syscall ABI (rdx/rcx)
            // and passes rusage = NULL in r8. EINTR is never restarted.
            c.b(&[0x48,0x83,0xff,2]);c.branch(&[0x0f,0x87],"invalid"); // idtype closed
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // test rsi,rsi; js
            c.b(&[0x48,0x81,0xfe,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x81,0xf8,0x80,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // cmp r8,128 (imm32: imm8 would sign-extend 0x80 to -128)
            c.b(&[0x49,0x89,0xd2,0x48,0x89,0xca]); // mov r10,rdx (options→arg4); mov rdx,rcx (infop→arg3)
            c.b(&[0x45,0x31,0xc0]); // xor r8d,r8d (rusage NULL)
            c.b(&[0xb8,247,0,0,0,0x0f,0x05,0xc3]); // waitid (247)
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sched_yield"=>{
            // No arguments; the kernel returns 0 on the voluntary
            // reschedule. Anything else is not a kernel outcome.
            c.b(&[0xb8,24,0,0,0,0x0f,0x05,0xc3]); // sched_yield
        }
        "__rt_host_sched_setparam"=>{
            // rdi=pid (0..INT_MAX), rsi=priority (0..99). The kernel
            // applies the current-policy rule (nonzero only for FIFO/RR)
            // and returns -EINVAL otherwise; never retried.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x83,0xfe,99]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,8,0x89,0x34,0x24]); // sub rsp,8; mov [rsp],esi
            c.b(&[0x48,0x89,0xe6]); // mov rsi,rsp (param*)
            c.b(&[0xb8,142,0,0,0,0x0f,0x05]); // sched_setparam
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sched_setscheduler"=>{
            // rdi=pid (0..INT_MAX), rsi=closed policy code (0..6), rdx=
            // priority (0..99). EPERM (no CAP_SYS_NICE) and the kernel's
            // per-policy EINVAL surface unchanged; never retried.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfe,6]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x83,0xfa,99]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,8,0x89,0x14,0x24]); // sub rsp,8; mov [rsp],edx (priority)
            c.b(&[0x48,0x89,0xe2]); // mov rdx,rsp (param* → syscall arg3; rsi keeps policy)
            c.b(&[0xb8,144,0,0,0,0x0f,0x05]); // sched_setscheduler
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sched_setaffinity"=>{
            // rdi=pid (0..INT_MAX), rsi=64-bit CPU mask (the facade has
            // already validated every id to 0..63 and a nonempty list).
            // cpusetsize is hard-wired 8; an all-zero mask surfaces the
            // kernel's -EINVAL; never retried.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xec,8,0x48,0x89,0x34,0x24]); // sub rsp,8; mov [rsp],rsi
            c.b(&[0x48,0xc7,0xc6,8,0,0,0]); // mov rsi,8 (cpusetsize)
            c.b(&[0x48,0x89,0xe2]); // mov rdx,rsp (mask*)
            c.b(&[0xb8,203,0,0,0,0x0f,0x05]); // sched_setaffinity
            c.b(&[0x48,0x83,0xc4,8,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        "__rt_host_sched_setattr"=>{
            // rdi=pid (0..INT_MAX), rsi=staged sched_attr record, rdx=size
            // (exactly 48 or 56 — the two UAPI versions). flags is 0 in
            // the request; EPERM/EINVAL from the kernel surface
            // unchanged; never retried.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0xfa,48]);c.branch(&[0x0f,0x84],"size_ok");
            c.b(&[0x48,0x83,0xfa,56]);c.branch(&[0x0f,0x85],"invalid");
            c.label("size_ok");
            c.b(&[0x31,0xd2]); // xor edx,edx (flags=0 → syscall arg3; size lives in attr.size)
            c.b(&[0xb8,0x3a,1,0,0,0x0f,0x05,0xc3]); // sched_setattr (314)
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]); // -EINVAL
        }
        _=>panic!("unknown checked host helper"),
    }
    c.end()
}

pub(crate) fn name(func:crate::stdlib::StdFn)->Option<&'static str> {
    use crate::stdlib::StdFn::*;
    Some(match func {
        ScopedExecute {..}=>"__rt_scope_execute_private",ScopedRun {..}=>"__rt_scope_run_joined",ScopedWordCreate=>"__rt_scope_word_create_checked",ScopedWordDrop=>"__rt_scope_word_drop_checked",ScopedWordLoad=>"__rt_scope_word_load",ScopedWordStore=>"__rt_scope_word_store",ScopedWordCas=>"__rt_scope_word_cas",ScopedWordWait=>"__rt_scope_word_wait",ScopedWordWake=>"__rt_scope_word_wake",
        TryResizeBuf=>"__rt_owned_try_resize",HostCreateNew=>"__rt_host_create_new",HostRenameNew=>"__rt_host_rename_new",HostClockRead=>"__rt_host_clock_read",HostSeek=>"__rt_host_seek",HostTruncate=>"__rt_host_truncate",HostFstat=>"__rt_host_fstat",HostLstat=>"__rt_host_lstat",HostEnvCount=>"__rt_host_env_count",HostEnvAt=>"__rt_host_env_at",
                HostMkdir=>"__rt_host_mkdir",HostRemove=>"__rt_host_remove",HostRename=>"__rt_host_rename",HostOpenDir=>"__rt_host_open_dir",HostReadDir=>"__rt_host_read_dir",HostReadlink=>"__rt_host_readlink",HostSymlink=>"__rt_host_symlink",HostLinkat=>"__rt_host_linkat",HostGetcwd=>"__rt_host_getcwd",HostUname=>"__rt_host_uname",HostGetrandom=>"__rt_host_getrandom",HostFallocate=>"__rt_host_fallocate",HostFadvise64=>"__rt_host_fadvise64",HostSyncFileRange=>"__rt_host_sync_file_range",HostSyncfs=>"__rt_host_syncfs",HostFlock=>"__rt_host_flock",HostSendfile=>"__rt_host_sendfile",HostCopyFileRange=>"__rt_host_copy_file_range",HostClockRes=>"__rt_host_clock_getres",HostClockSleep=>"__rt_host_clock_nanosleep",HostEpollPwait2=>"__rt_host_epoll_pwait2",HostIdentity=>"__rt_host_identity",HostSessionQuery=>"__rt_host_session_query",HostResIds=>"__rt_host_res_ids",HostGroups=>"__rt_host_groups",HostGroupsCount=>"__rt_host_groups_count",HostRlimit=>"__rt_host_rlimit",HostRusage=>"__rt_host_rusage",HostGetcpu=>"__rt_host_getcpu",HostSysinfo=>"__rt_host_sysinfo",HostTimes=>"__rt_host_times",HostGetpriority=>"__rt_host_getpriority",HostIoprioGet=>"__rt_host_ioprio_get",HostSchedGetscheduler=>"__rt_host_sched_getscheduler",HostSchedGetparam=>"__rt_host_sched_getparam",HostSchedGetPriorityMin=>"__rt_host_sched_get_priority_min",HostSchedGetPriorityMax=>"__rt_host_sched_get_priority_max",HostSchedRrGetInterval=>"__rt_host_sched_rr_get_interval",HostSchedGetattr=>"__rt_host_sched_getattr",HostCapget=>"__rt_host_capget",HostNanosleep=>"__rt_host_nanosleep",HostMembarrier=>"__rt_host_membarrier",HostStatx=>"__rt_host_statx",HostFstatat=>"__rt_host_fstatat",HostAccess=>"__rt_host_access",HostFaccessat=>"__rt_host_faccessat",HostFaccessat2=>"__rt_host_faccessat2",HostStatfs=>"__rt_host_statfs",HostFstatfs=>"__rt_host_fstatfs",HostFchmod=>"__rt_host_fchmod",HostFchmodat=>"__rt_host_fchmodat",HostFchown=>"__rt_host_fchown",HostFchownat=>"__rt_host_fchownat",HostLchown=>"__rt_host_lchown",HostMkdirat=>"__rt_host_mkdirat",HostTruncatePath=>"__rt_host_truncate_path",
                HostRun=>"__rt_host_run",HostSignal=>"__rt_host_signal",HostPollOne=>"__rt_host_poll_one",HostPollMany=>"__rt_host_poll_many",HostSocketOpen=>"__rt_host_socket_open",HostSocketOpen6=>"__rt_host_socket_open6",HostSocketError=>"__rt_host_socket_error",HostSocketDisconnect=>"__rt_host_socket_disconnect",HostSocketConnect=>"__rt_host_socket_connect",HostSocketBind=>"__rt_host_socket_bind",HostSocketConnect6=>"__rt_host_socket_connect6",HostSocketMulticast=>"__rt_host_socket_multicast",HostSocketBind6=>"__rt_host_socket_bind6",HostSocketListen=>"__rt_host_socket_listen",HostSocketShutdown=>"__rt_host_socket_shutdown",HostSocketNonblocking=>"__rt_host_socket_nonblocking",HostSocketLocal=>"__rt_host_socket_local",HostSocketPeer=>"__rt_host_socket_peer",HostSocketAccept=>"__rt_host_socket_accept",HostSocketPair=>"__rt_host_socket_pair",HostXattrGet=>"__rt_host_xattr_get",HostXattrSet=>"__rt_host_xattr_set",HostXattrList=>"__rt_host_xattr_list",HostXattrRemove=>"__rt_host_xattr_remove",HostInotifyOpen=>"__rt_host_inotify_open",HostInotifyAdd=>"__rt_host_inotify_add",HostInotifyRemove=>"__rt_host_inotify_remove",HostEpollOpen=>"__rt_host_epoll_open",HostEpollCtl=>"__rt_host_epoll_ctl",HostEpollWait=>"__rt_host_epoll_wait",HostEpollPwait=>"__rt_host_epoll_pwait",HostTimerfdCreate=>"__rt_host_timerfd_create",HostTimerfdSettime=>"__rt_host_timerfd_settime",HostTimerfdGettime=>"__rt_host_timerfd_gettime",HostMemfdCreate=>"__rt_host_memfd_create",HostReadv2=>"__rt_host_readv2",HostWritev2=>"__rt_host_writev2",HostPread=>"__rt_host_pread",HostPwrite=>"__rt_host_pwrite",HostPreadv=>"__rt_host_preadv",HostPwritev=>"__rt_host_pwritev",HostPreadv2=>"__rt_host_preadv2",HostPwritev2=>"__rt_host_pwritev2",HostSplice=>"__rt_host_splice",HostVmsplice=>"__rt_host_vmsplice",HostTee=>"__rt_host_tee",HostFdDup3=>"__rt_host_fd_dup3",HostFdPipe=>"__rt_host_fd_pipe",HostFdDup=>"__rt_host_fd_dup",HostFdSync=>"__rt_host_fd_sync",HostFdDataSync=>"__rt_host_fd_data_sync",HostMemfdGetSeals=>"__rt_host_memfd_get_seals",HostMemfdAddSeal=>"__rt_host_memfd_add_seal",HostEventfdOpen=>"__rt_host_eventfd_open",HostPidfdOpen=>"__rt_host_pidfd_open",HostPidfdSendSignal=>"__rt_host_pidfd_send_signal",HostSocketOption=>"__rt_host_socket_option",HostSocketTimeout=>"__rt_host_socket_timeout",HostSocketMulticastInterface=>"__rt_host_socket_multicast_interface",HostSocketIpOption=>"__rt_host_socket_ip_option",HostSocketSend=>"__rt_host_socket_send",HostSocketSendTo=>"__rt_host_socket_send_to",HostSocketRecvFrom=>"__rt_host_socket_recv_from",HostSocketRecv=>"__rt_host_socket_recv",HostChmod=>"__rt_host_chmod",        AllocBuf=>"__rt_owned_alloc",FreeBuf=>"__rt_owned_free",HostXattrPathGet=>"__rt_host_xattr_path_get",HostXattrPathSet=>"__rt_host_xattr_path_set",HostXattrPathList=>"__rt_host_xattr_path_list",HostXattrPathRemove=>"__rt_host_xattr_path_remove",HostXattrLpathGet=>"__rt_host_xattr_lpath_get",HostXattrLpathSet=>"__rt_host_xattr_lpath_set",HostXattrLpathList=>"__rt_host_xattr_lpath_list",HostXattrLpathRemove=>"__rt_host_xattr_lpath_remove",HostSocketSendMsg=>"__rt_host_socket_sendmsg",HostSocketRecvMsg=>"__rt_host_socket_recvmsg",HostSocketSendMmsg=>"__rt_host_socket_sendmmsg",HostSocketRecvMmsg=>"__rt_host_socket_recvmmsg",HostSetpgid=>"__rt_host_setpgid",HostSetsid=>"__rt_host_setsid",HostSetpriority=>"__rt_host_setpriority",HostSetrlimit=>"__rt_host_setrlimit",HostReadahead=>"__rt_host_readahead",HostOpenat2=>"__rt_host_openat2",HostPidfdGetfd=>"__rt_host_pidfd_getfd",HostUtime=>"__rt_host_utime",HostUtimes=>"__rt_host_utimes",HostFutimesat=>"__rt_host_futimesat",HostUtimensat=>"__rt_host_utimensat",HostRunAt=>"__rt_host_run_at",FutexWaitv=>"__rt_page_futex_waitv",FutexWake=>"__rt_page_futex_wake",
        HostSigProcmask=>"__rt_host_sigprocmask",HostSigpending=>"__rt_host_sigpending",HostSigsuspend=>"__rt_host_sigsuspend",HostSigtimedwait=>"__rt_host_sigtimedwait",HostSigqueue=>"__rt_host_sigqueue",HostTgSigqueue=>"__rt_host_tgsigqueue",HostSignalfd=>"__rt_host_signalfd",HostTgkill=>"__rt_host_tgkill",HostPselect=>"__rt_host_pselect",HostWaitid=>"__rt_host_waitid",HostSchedYield=>"__rt_host_sched_yield",HostSchedSetparam=>"__rt_host_sched_setparam",HostSchedSetscheduler=>"__rt_host_sched_setscheduler",HostSchedSetaffinity=>"__rt_host_sched_setaffinity",HostSchedSetattr=>"__rt_host_sched_setattr",
                MapPages=>"__rt_page_map",ProtectPages=>"__rt_page_protect",UnmapPages=>"__rt_page_unmap",MappedLen=>"__rt_page_len",MappedRead=>"__rt_page_read",MappedWrite=>"__rt_page_write",AdvisePages=>"__rt_page_advise",Msync=>"__rt_page_msync",Mincore=>"__rt_page_mincore",Mlock=>"__rt_page_mlock",Munlock=>"__rt_page_munlock",Mlock2=>"__rt_page_mlock2",
        HostArgCount=>"__rt_host_arg_count",HostArgAt=>"__rt_host_arg_at",HostOpen=>"__rt_host_open",
        HostReadByte=>"__rt_host_read_byte",HostWriteByte=>"__rt_host_write_byte",HostClose=>"__rt_host_close",HostRead=>"__rt_host_read",HostWrite=>"__rt_host_write",
        SchedSpawn|IoFuture|IrqFuture=>"__rt_sched_spawn",SchedPoll=>"__rt_sched_poll",SchedValue=>"__rt_sched_value",SchedYield=>"__rt_sched_yield",SchedSelect2=>"__rt_sched_select2",SchedSelect3=>"__rt_sched_select3",SchedRun=>"__rt_sched_run",SchedCancel=>"__rt_sched_cancel",SchedIoPoll=>"__rt_sched_io_poll",
        SchedMmap=>"__rt_sched_mmap",SchedFork=>"__rt_sched_fork",SchedWait=>"__rt_sched_wait",SchedLoad=>"__rt_sched_load",SchedStore=>"__rt_sched_store",SchedWorkers=>"__rt_sched_workers",
        ChanCreate=>"__rt_chan_create",ChanSend=>"__rt_chan_send",ChanReceive=>"__rt_chan_receive",ChanClose=>"__rt_chan_close",
        _=>return None,
    })
}
/// Traverse only verified programs; sorted helper names make emission deterministic.
pub(crate) fn used(p:&crate::ast::CompiledProgram)->std::collections::BTreeSet<&'static str> {
    scan(p.funcs.iter().flat_map(|f|&f.body).collect(),&[],false)
}
/// External memory writes not modeled by the speculative static-array driver.
/// Includes transactional allocation status outputs, through transitive calls.
/// Unknown callees conservatively may write without a complete directory.
pub(crate) fn may_read_memory(body:&[crate::ast::SirStmt],funcs:&[crate::ast::SirFunc])->bool {
    scan(body.iter().collect(),funcs,true).iter().any(|n|matches!(*n,"__rt_scope_execute_private"|"__rt_scope_run_joined"|"__rt_scope_word_create_checked"|"__rt_scope_word_drop_checked"|"__rt_scope_word_load"|"__rt_scope_word_store"|"__rt_scope_word_cas"|"__rt_scope_word_wait"|"__rt_scope_word_wake"|"__rt_owned_try_resize"|"__rt_host_readv2"|"__rt_host_pread"|"__rt_host_preadv"|"__rt_host_preadv2"|"__rt_page_mincore"|"__rt_host_read"|"__rt_host_read_dir"|"__rt_host_readlink"|"__rt_host_getcwd"|"__rt_host_uname"|"__rt_host_xattr_get"|"__rt_host_xattr_list"|"__rt_host_epoll_wait"|"__rt_host_epoll_pwait"|"__rt_host_timerfd_gettime"|"__rt_host_getrandom"|"__rt_host_getcpu"|"__rt_host_sysinfo"|"__rt_host_times"|"__rt_host_getpriority"|"__rt_host_ioprio_get"|"__rt_host_sched_getscheduler"|"__rt_host_sched_getparam"|"__rt_host_sched_get_priority_min"|"__rt_host_sched_get_priority_max"|"__rt_host_sched_rr_get_interval"|"__rt_host_sched_getattr"|"__rt_host_capget"|"__rt_host_clock_getres"|"__rt_host_epoll_pwait2"|"__rt_host_pselect"|"__rt_host_res_ids"|"__rt_host_groups"|"__rt_host_rlimit"|"__rt_host_rusage"|"__rt_host_xattr_path_get"|"__rt_host_xattr_lpath_get"|"__rt_host_xattr_path_list"|"__rt_host_xattr_lpath_list"|"__rt_host_socket_recvmsg"|"__rt_host_socket_recvmmsg"|"__rt_host_statx"|"__rt_host_fstatat"|"__rt_host_statfs"|"__rt_host_fstatfs"))
}
fn scan<'a>(mut stmts:Vec<&'a crate::ast::SirStmt>,funcs:&'a [crate::ast::SirFunc],follow:bool)->std::collections::BTreeSet<&'static str> {
    use crate::ast::{SirStmt as S,SirExpr as E,SirCfgTerm as T};
    let mut names=std::collections::BTreeSet::new();
    let mut seen=std::collections::HashSet::new();let mut exprs=Vec::new();
    loop {
    while let Some(s)=stmts.pop(){match s {
        S::Let {init,..}|S::Assign {val:init,..}|S::Expr(init)|S::Return(Some(init))=>exprs.push(init),
        S::IndexAssign {idx,val,..}=>exprs.extend([idx,val]),S::FieldAssign {val,..}=>exprs.push(val),
        S::If {cond,then_body,else_body}=>{exprs.push(cond);stmts.extend(then_body);stmts.extend(else_body);},
        S::While {cond,body}=>{exprs.push(cond);stmts.extend(body);},S::ForRange {start,end,body,is_parallel,..}=>{exprs.extend([start,end]);stmts.extend(body);if *is_parallel{for n in ["__rt_scope_fork_registered","__rt_scope_wait_exact","__rt_sched_workers","__rt_sched_mmap","__rt_sched_store"]{names.insert(n);}}},
        S::Switch {scrut,cases,default_body}=>{exprs.push(scrut);stmts.extend(default_body);for (_,b)in cases{stmts.extend(b);}},
        S::CfgGraph {blocks,..}=>for b in blocks{stmts.extend(&b.stmts);match &b.term{T::Branch {cond,..}|T::Return(Some(cond))=>exprs.push(cond),_=>{}}},
        S::TailCallSelf {args}=>exprs.extend(args),S::Prefetch {idx,..}=>exprs.push(idx),_=>{},
    }}
    while let Some(e)=exprs.pop(){if follow{if let E::Call {func_name,..}=e{if seen.insert(func_name.as_str()){if let Some(f)=funcs.iter().find(|f|f.name==*func_name){stmts.extend(&f.body);}else{names.insert("__rt_host_read");}}}}if let E::StdCall {func,..}=e{if let Some(n)=name(*func){names.insert(n);}}if matches!(e,E::Await{..}){names.insert("__rt_sched_value");}if matches!(e,E::ParReduce{..}){for n in ["__rt_sched_mmap","__rt_scope_fork_registered","__rt_scope_wait_exact","__rt_sched_load","__rt_sched_store","__rt_sched_workers"]{names.insert(n);}}exprs.extend(crate::sir_verify::expr_children(e));}
    if stmts.is_empty(){break;}
    }
    names
}

// Linux x86-64 anonymous page mappings. The first 4 KiB page is private
// runtime metadata; the payload starts at the next page boundary, so mprotect
// can never make the owner header inaccessible. No address escapes to Golda.
// MappedPages is a linear owner represented by this private mapping base.
fn page_map(name:&str)->Vec<u8> {
    let mut c=Code::default();
    match name {
        "__rt_page_map"=>{
            // rdi=logical bytes, rsi=status ptr, rdx=status slice length.
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x8c],"bad_status");
            c.b(&[0x48,0x83,0xec,48,0x48,0x89,0x34,0x24,0x48,0x89,0x7c,0x24,16]);
            c.b(&[0x48,0x83,0xff,1]);c.branch(&[0x0f,0x8c],"invalid");
            // payload = round_up(bytes, 4096); total = one metadata page + payload
            c.b(&[0x48,0x89,0xf8,0x48,0x05,0xff,0x0f,0,0]);c.branch(&[0x0f,0x80],"overflow");
            c.b(&[0x48,0x25,0,0xf0,0xff,0xff,0x48,0x05,0,0x10,0,0]);c.branch(&[0x0f,0x80],"overflow");
            c.b(&[0x48,0x89,0x44,0x24,8]);
            // mmap(NULL,total,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0)
            c.b(&[0x31,0xff,0x48,0x8b,0x74,0x24,8,0xba,3,0,0,0,0x41,0xba,0x22,0,0,0,0x49,0xc7,0xc0,0xff,0xff,0xff,0xff,0x45,0x31,0xc9,0xb8,9,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x3d,1,0xf0,0xff,0xff]);c.branch(&[0x0f,0x83],"sys_error");
            c.b(&[0x49,0x89,0xc0]); // r8 = metadata base
            c.b(&[0x48,0x8b,0x44,0x24,16,0x49,0x89,0x00]); // logical bytes
            c.b(&[0x48,0x8b,0x44,0x24,8,0x49,0x89,0x40,8]); // total mapping length
            c.b(&[0x49,0xc7,0x40,16,3,0,0,0]); // initial PROT_READ|PROT_WRITE
            c.b(&[0x49,0xc7,0x40,24,0x50,0x41,0x4d,0x50]); // PMAP magic
            c.b(&[0x48,0x8b,0x14,0x24,0x48,0xc7,0x02,0,0,0,0,0x4c,0x89,0xc0]);
            c.branch(&[0xe9],"return");
            c.label("sys_error");c.b(&[0x48,0x89,0x44,0x24,32]);c.b(&[0x48,0x8b,0x14,0x24,0x48,0x8b,0x44,0x24,32,0x48,0x89,0x02,0x31,0xc0]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]);c.branch(&[0xe9],"status_error");
            c.label("overflow");c.b(&[0x48,0xc7,0xc0,0xb5,0xff,0xff,0xff]);
            c.label("status_error");c.b(&[0x48,0x8b,0x14,0x24,0x48,0x89,0x02,0x31,0xc0]);c.branch(&[0xe9],"return");
            c.label("bad_status");c.b(&[0xbf,102,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("return");c.b(&[0x48,0x83,0xc4,48,0xc3]);
        }
        "__rt_page_protect"=>{
            // rdi=owner, rsi=PageAccess tag, rdx=status ptr, rcx=status len.
            c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x8c],"bad_status");
            c.b(&[0x48,0x83,0xec,40,0x48,0x89,0x14,0x24,0x48,0x89,0x7c,0x24,8,0x48,0x89,0x74,0x24,16]);
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xfe,2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xf0,0x48,0x83,0xf8,1]);c.branch(&[0x0f,0x84],"prot_read");
            c.b(&[0x48,0x83,0xf8,2]);c.branch(&[0x0f,0x84],"prot_rw");
            c.b(&[0x31,0xd2]);c.branch(&[0xe9],"prot_ready");
            c.label("prot_read");c.b(&[0xba,1,0,0,0]);c.branch(&[0xe9],"prot_ready");
            c.label("prot_rw");c.b(&[0xba,3,0,0,0]);
            c.label("prot_ready");c.b(&[0x89,0x54,0x24,24]);
            // mprotect(base + 4096,total - 4096,protection)
            c.b(&[0x48,0x8b,0x7c,0x24,8,0x48,0x8b,0x77,8,0x48,0x81,0xee,0,0x10,0,0,0x48,0x81,0xc7,0,0x10,0,0,0x8b,0x54,0x24,24,0xb8,10,0,0,0,0x0f,0x05]);
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"sys_error");
            c.b(&[0x48,0x8b,0x7c,0x24,8,0x8b,0x54,0x24,24,0x48,0x89,0x57,16]);
            c.b(&[0x48,0x8b,0x14,0x24,0x48,0xc7,0x02,0,0,0,0,0x48,0x8b,0x44,0x24,8]);c.branch(&[0xe9],"return");
            c.label("sys_error");c.b(&[0x48,0x89,0x44,0x24,32,0x48,0x8b,0x14,0x24,0x48,0x8b,0x44,0x24,32,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0x48,0x8b,0x14,0x24,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8]);c.branch(&[0xe9],"return");
            c.label("bad_status");c.b(&[0xbf,102,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("return");c.b(&[0x48,0x83,0xc4,40,0xc3]);
        }
        "__rt_page_unmap"=>{
            // rdi=owner, rsi=status ptr, rdx=status len. Empty owner is no-op.
            c.b(&[0x48,0x83,0xfa,1]);c.branch(&[0x0f,0x8c],"bad_status");
            c.b(&[0x48,0x83,0xec,32,0x48,0x89,0x34,0x24,0x48,0x89,0x7c,0x24,8]);
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"empty");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x8b,0x77,8,0xb8,11,0,0,0,0x0f,0x05,0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"sys_error");
            c.label("empty");c.b(&[0x48,0x8b,0x14,0x24,0x48,0xc7,0x02,0,0,0,0,0x31,0xc0]);c.branch(&[0xe9],"return");
            c.label("sys_error");c.b(&[0x48,0x89,0x44,0x24,16,0x48,0x8b,0x14,0x24,0x48,0x8b,0x44,0x24,16,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8]);c.branch(&[0xe9],"return");
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0x48,0x89,0x44,0x24,16,0x48,0x8b,0x14,0x24,0x48,0x8b,0x44,0x24,16,0x48,0x89,0x02,0x48,0x8b,0x44,0x24,8]);c.branch(&[0xe9],"return");
            c.label("bad_status");c.b(&[0xbf,102,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
            c.label("return");c.b(&[0x48,0x83,0xc4,32,0xc3]);
        }
        "__rt_page_advise"=>{
            // rdi=opaque live owner; rsi=PageAdvice tag 0..2. Only NORMAL,
            // RANDOM and SEQUENTIAL; no content-discarding advice. Metadata
            // page is excluded. On failure the borrowed owner is unchanged.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x83,0xfe,2]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x89,0xf2]); // rdx = advice
            c.b(&[0x48,0x8b,0x77,8,0x48,0x81,0xee,0,0x10,0,0,0x48,0x81,0xc7,0,0x10,0,0]);
            c.b(&[0xb8,28,0,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_msync"=>{
            // rdi=live owner, rsi=byte offset (page-aligned), rdx=len
            // (page-aligned, >0) inside the logical mapping, rcx=MsSync
            // tag 0=Sync/1=Async/2=Invalidate -> kernel bits 4/1/2.
            // Range validation precedes the syscall; a local reject
            // issues nothing. No EINTR restart: an interrupted flush is
            // re-requested explicitly by the caller. Returns 0 or the
            // kernel error unchanged.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid"); // offset >= 0
            c.b(&[0x48,0xf7,0xc6,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid"); // offset page-aligned
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x8e],"invalid"); // len > 0
            c.b(&[0x48,0xf7,0xc2,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid"); // len page-aligned
            c.b(&[0x48,0x89,0xf0,0x48,0x01,0xd0]);c.branch(&[0x0f,0x82],"invalid"); // offset+len no carry
            c.b(&[0x48,0x3b,0x07]);c.branch(&[0x0f,0x87],"invalid"); // within logical bytes
            c.b(&[0x48,0x83,0xf9,0]);c.branch(&[0x0f,0x84],"tag_sync");
            c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x84],"tag_async");
            c.b(&[0x41,0xbb,2,0,0,0]);c.branch(&[0xe9],"tag_done"); // Invalidate
            c.label("tag_sync");c.b(&[0x41,0xbb,4,0,0,0]);c.branch(&[0xe9],"tag_done"); // MS_SYNC
            c.label("tag_async");c.b(&[0x41,0xbb,1,0,0,0]); // MS_ASYNC
            c.label("tag_done");
            c.b(&[0x48,0x81,0xc7,0,0x10,0,0]); // rdi += 4096 payload
            c.b(&[0x48,0x01,0xf7]); // rdi += offset
            c.b(&[0x48,0x89,0xd6]); // rsi = len
            c.b(&[0x4c,0x89,0xda]); // rdx = MS_* bits
            c.b(&[0xb8,26,0,0,0,0x0f,0x05,0xc3]); // msync(26)
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_mincore"=>{
            // rdi=live owner, rsi=page-aligned offset, rdx=page-aligned
            // len>0 inside the logical mapping, rcx/r8 = caller out
            // vector whose length must equal len/4096 (<=4096 slots =
            // 16 MiB documented cap). The kernel writes a private zeroed
            // stack staging buffer; the caller's bytes are published ONLY
            // after a successful syscall, and -EINTR restarts the query
            // before any copy-out (read-only query: retry is safe, same
            // contract as getcwd/lstat).
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0xf7,0xc6,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x8e],"invalid");
            c.b(&[0x48,0xf7,0xc2,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x89,0xf0,0x48,0x01,0xd0]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x3b,0x07]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x49,0x89,0xd1]); // r9 = len
            c.b(&[0x49,0xc1,0xe9,12]); // r9 >>= 12 slot count
            c.b(&[0x49,0x81,0xf9,0,0x10,0,0]);c.branch(&[0x0f,0x87],"invalid"); // <= 4096 slots
            c.b(&[0x4d,0x39,0xc8]);c.branch(&[0x0f,0x85],"invalid"); // out len == slots
            c.b(&[0x49,0x89,0xca]); // r10 = out ptr
            c.b(&[0x49,0x89,0xfb]); // r11 = owner
            c.b(&[0x48,0x81,0xec,0,0x10,0,0]); // sub rsp,4096 staging
            c.b(&[0x48,0x89,0xe7,0x4c,0x89,0xc9,0x31,0xc0,0xf3,0xaa]); // zero staging
            c.b(&[0x4c,0x89,0xdf,0x48,0x81,0xc7,0,0x10,0,0,0x48,0x01,0xf7]); // addr = owner+4096+offset
            c.b(&[0x48,0x89,0xd6,0x48,0x89,0xe2]); // rsi=len, rdx=staging
            c.label("io");c.b(&[0xb8,27,0,0,0,0x0f,0x05,0x48,0x83,0xf8,0xfc]);c.branch(&[0x0f,0x84],"io"); // mincore(27), retry EINTR
            c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x85],"fail");
            c.b(&[0x4c,0x89,0xd7,0x48,0x89,0xe6,0x4c,0x89,0xc9,0xf3,0xa4]); // copy-out: rdi=out(r10), rsi=staging, rcx=slots
            c.b(&[0x31,0xc0,0x48,0x81,0xc4,0,0x10,0,0,0xc3]);
            c.label("fail");c.b(&[0x48,0x81,0xc4,0,0x10,0,0,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_mlock"|"__rt_page_mlock2"|"__rt_page_munlock"=>{
            // rdi=live owner, rsi=page-aligned offset, rdx=page-aligned
            // len>0 inside the logical mapping. Range validation precedes
            // the syscall; EPERM/ENOMEM and every other kernel error
            // surface unchanged (the borrowed owner is never invalidated
            // and no retry runs: a cancelled lock request must stay
            // observable). mlock2 additionally takes rcx=onfault bool
            // (closed 0/1) forwarded as the MLOCK_ONFAULT flag bit.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0xf7,0xc6,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x8e],"invalid");
            c.b(&[0x48,0xf7,0xc2,0xff,0x0f,0,0]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x89,0xf0,0x48,0x01,0xd0]);c.branch(&[0x0f,0x82],"invalid");
            c.b(&[0x48,0x3b,0x07]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x81,0xc7,0,0x10,0,0,0x48,0x01,0xf7]); // addr = base + offset
            if name=="__rt_page_mlock2" {
                c.b(&[0x48,0x83,0xf9,1]);c.branch(&[0x0f,0x87],"invalid"); // cmp rcx,1; ja
                c.b(&[0x48,0x89,0xd6]); // mov rsi,rdx (len; preserve before flags overwrite)
                c.b(&[0x48,0x89,0xca]); // mov rdx,rcx (flags)
            } else {
                c.b(&[0x48,0x89,0xd6]); // mov rsi,rdx (len)
            }
            let nr=if name=="__rt_page_mlock" {149} else if name=="__rt_page_mlock2" {325} else {150};
            c.b(&[0xb8,nr as u8,(nr>>8) as u8,0,0,0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_futex_waitv"=>{
            // rdi=live owner, rsi=page-local byte offset (4-aligned, off+4
            // inside capacity), rdx=expected value (u32 domain), rcx=timeout
            // ms (<0 = forever). Owner tag + range run through the page-write
            // validation; a private64-byte frame holds the one futex_waitv
            // {val@0, uaddr=owner+4096+off@8, flags=130@16, reserved=0@20}
            // plus an optional absolute timespec@32 (clock_gettime228 +
            // rel). syscall449: rdi=&waitv, rsi=1, rdx=0, r8=clockid1,
            // r10=&ts or NULL. Result as-is (>=0 woken, -ETIMEDOUT/-EINTR
            // surface); NO restart — the wait carries a deadline.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"pre_invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"pre_invalid");
            c.b(&[0x48,0x83,0xec,0x40]); // sub rsp,64
            c.b(&[0x48,0x89,0x14,0x24]); // waitv.val = rdx
            c.b(&[0x4c,0x8b,0x07]); // r8 = capacity (logical bytes)
            c.b(&[0x49,0x89,0xf1]); // r9 = offset (rsi arg — header+0x10 is prot, not offset)
            c.b(&[0x4d,0x39,0xc1]);c.branch(&[0x0f,0x87],"invalid"); // offset >= capacity (jae)
            c.b(&[0x41,0xf7,0xc1,3,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // offset%4
            c.b(&[0x4d,0x8d,0x51,0x04]); // lea r10,[r9+4]
            c.b(&[0x4d,0x39,0xc2]);c.branch(&[0x0f,0x87],"invalid"); // off+4 > capacity
            c.b(&[0x48,0x8d,0x87,0x00,0x10,0,0]); // lea rax,[rdi+0x1000]
            c.b(&[0x4c,0x01,0xc8]); // add rax,r9
            c.b(&[0x48,0x89,0x44,0x24,8]); // waitv.uaddr
            c.b(&[0xc7,0x44,0x24,0x10,0x82,0,0,0]); // flags =130 (FUTEX_32|PRIVATE)
            c.b(&[0xc7,0x44,0x24,0x14,0,0,0,0]); // reserved =0
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid"); // val <0 cannot pack into u32
            c.b(&[0xb8,0xff,0xff,0xff,0xff]); // mov eax,0xffffffff (zero-extended — cmp r64,imm32 would sign-extend!)
            c.b(&[0x48,0x39,0xc2]);c.branch(&[0x0f,0x87],"invalid"); // val > u32
            c.b(&[0x48,0x83,0xf9,0]);c.branch(&[0x0f,0x88],"timeout_zero"); // rel<0 -> forever
            c.b(&[0x48,0x89,0x4c,0x24,0x30]); // park rel
            c.b(&[0xbf,1,0,0,0]); // CLOCK_MONOTONIC (matches waitv clockid)
            c.b(&[0x48,0x8d,0x74,0x24,0x20]); // lea rsi,[rsp+0x20]
            c.b(&[0xb8,0xe4,0,0,0,0x0f,0x05]); // clock_gettime(228)
            c.b(&[0x48,0x8b,0x44,0x24,0x20]); // now.sec
            c.b(&[0x48,0x03,0x44,0x24,0x30]); // + rel
            c.b(&[0x48,0xb9,0x00,0xca,0x9a,0x3b,0,0,0,0]); // rcx =1e9
            c.b(&[0x31,0xd2]);c.b(&[0x48,0xf7,0xf1]); // div rcx
            c.b(&[0x48,0x89,0x44,0x24,0x20]); // ts.sec
            c.b(&[0x48,0x89,0x54,0x24,0x28]); // ts.nsec
            c.b(&[0x4c,0x8d,0x54,0x24,0x20]); // lea r10,[rsp+0x20]
            c.b(&[0xeb,0x03]); // jmp syscall_part (skip the forever path)
            c.label("timeout_zero");c.b(&[0x4d,0x31,0xd2]); // r10 =0
            c.label("syscall_part");
            c.b(&[0x48,0x89,0xe7]); // rdi = &waitv
            c.b(&[0xbe,1,0,0,0]); // esi = nr_futexes =1
            c.b(&[0x31,0xd2]); // edx = waitv flags =0
            c.b(&[0x41,0xb8,1,0,0,0]); // r8d = clockid =1 (CLOCK_MONOTONIC)
            c.b(&[0xb8,0xc1,1,0,0]); // eax =449
            c.b(&[0x0f,0x05]);
            c.b(&[0x48,0x83,0xc4,0x40,0xc3]); // add rsp,64; ret (result as-is)
            c.label("invalid");c.b(&[0x48,0x83,0xc4,0x40,0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
            c.label("pre_invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_futex_wake"=>{
            // rdi=live owner, rsi=page-local byte offset (4-aligned, off+4
            // inside capacity), rdx=number of waiters ([0,INT_MAX]). Same
            // offset domain as waitv; then a pure register syscall:
            // futex(202, uaddr=owner+4096+off, FUTEX_WAKE_PRIVATE=129,
            // count, NULL, NULL, 0). Result as-is (>=0 woken, 0 when
            // nothing waited); no stack, no timeout, no restart.
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x4c,0x8b,0x07]); // r8 = capacity (logical bytes)
            c.b(&[0x49,0x89,0xf1]); // r9 = offset (rsi arg)
            c.b(&[0x4d,0x39,0xc1]);c.branch(&[0x0f,0x87],"invalid"); // off >= capacity (jae)
            c.b(&[0x41,0xf7,0xc1,3,0,0,0]);c.branch(&[0x0f,0x85],"invalid"); // off%4
            c.b(&[0x4d,0x8d,0x51,0x04]); // lea r10,[r9+4]
            c.b(&[0x4d,0x39,0xc2]);c.branch(&[0x0f,0x87],"invalid"); // off+4 > capacity
            c.b(&[0x48,0x85,0xd2]);c.branch(&[0x0f,0x88],"invalid"); // count >=0
            c.b(&[0x48,0x81,0xfa,0xff,0xff,0xff,0x7f]);c.branch(&[0x0f,0x8f],"invalid"); // <=INT_MAX
            c.b(&[0x48,0x8d,0xbf,0x00,0x10,0,0]); // lea rdi,[rdi+0x1000]
            c.b(&[0x4c,0x01,0xcf]); // add rdi,r9 (uaddr += off)
            c.b(&[0xbe,0x81,0,0,0]); // esi = FUTEX_WAKE_PRIVATE =129
            c.b(&[0xb8,202,0,0,0]); // eax = futex
            c.b(&[0x0f,0x05,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_len"=>{
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x8b,0x07,0xc3]);c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_read"=>{
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x3b,0x37]);c.branch(&[0x0f,0x83],"invalid");
            c.b(&[0x48,0xf7,0x47,16,1,0,0,0]);c.branch(&[0x0f,0x84],"denied");
            c.b(&[0x48,0x8d,0x94,0x37,0,0x10,0,0,0x0f,0xb6,0x02,0xc3]);
            c.label("denied");c.b(&[0x48,0xc7,0xc0,0xf3,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        "__rt_page_write"=>{
            c.b(&[0x48,0x85,0xff]);c.branch(&[0x0f,0x84],"invalid");
            c.b(&[0x48,0x81,0x7f,24,0x50,0x41,0x4d,0x50]);c.branch(&[0x0f,0x85],"invalid");
            c.b(&[0x48,0x85,0xf6]);c.branch(&[0x0f,0x88],"invalid");
            c.b(&[0x48,0x3b,0x37]);c.branch(&[0x0f,0x83],"invalid");
            c.b(&[0x48,0x81,0xfa,0xff,0,0,0]);c.branch(&[0x0f,0x87],"invalid");
            c.b(&[0x48,0x83,0x7f,16,3]);c.branch(&[0x0f,0x85],"denied");
            c.b(&[0x48,0x8d,0x8c,0x37,0,0x10,0,0,0x88,0x11,0x31,0xc0,0xc3]);
            c.label("denied");c.b(&[0x48,0xc7,0xc0,0xf3,0xff,0xff,0xff,0xc3]);
            c.label("invalid");c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff,0xc3]);
        }
        _=>unreachable!(),
    }
    c.end()
}

// Linux x86-64 synchronous exec boundary. The 37000-byte private frame is
// mmap-backed and addressed through rbp, keeping the real stack available for
// signals and epilogue unwinding. Frame offsets: path at 0 (4096 bytes), argv
// at 4096 (4097 pointers), pipe/duplicate fds at 36872..36892, original fds at
// 36896..36920, saved error/pid/status/exec-error/null-env at 36920..36960.
// Validate ALL original descriptors before creating any fd (avoid accidentally
// making an invalid later input valid). Duplicate and relocate above fd 2 so
// stdio cycles/closed standard slots cannot overwrite the exec-error pipe.
// Parent always closes temporaries and waits for the exact forked pid. Child
// marks inherited fds CLOEXEC, dup2s stdio, execves with empty env; on failure
// reports -errno through the CLOEXEC pipe and exits 127 without parent cleanup.
// Encodings carry readable instruction comments; no assembler/build helper is
// needed by the compiler or emitted executable. Port with this module to G.
fn process_run(at:bool)->Vec<u8> {
    let input_bytes:usize=if at{48}else{56};
    let mut c=Code::default();
    // Save incoming argument registers before mmap clobbers them. These
    // pushes are above the callee-saved register block in the original stack.
    if at {
        c.b(&[0x57]); // push rdi — dirfd
        c.b(&[0x56]); // push rsi — file pointer
        c.b(&[0x52]); // push rdx — file length
        c.b(&[0x51]); // push rcx — argv pointer
        c.b(&[0x41,0x50]); // push r8 — argv length
        c.b(&[0x41,0x51]); // push r9 — packed fds
    } else {
        c.b(&[0x57]); // push rdi — path pointer
        c.b(&[0x56]); // push rsi — path length
        c.b(&[0x52]); // push rdx — argv pointer
        c.b(&[0x51]); // push rcx — argv length
        c.b(&[0x41,0x50]); // push r8 — stdin
        c.b(&[0x41,0x51]); // push r9 — stdout
        c.b(&[0x41,0x52]); // push r10 — stderr
    }
    c.b(&[0x53]); // push   rbx
    c.b(&[0x55]); // push   rbp
    c.b(&[0x41,0x54]); // push   r12
    c.b(&[0x41,0x55]); // push   r13
    c.b(&[0x41,0x56]); // push   r14
    c.b(&[0x41,0x57]); // push   r15
    // Allocate the 37000-byte frame outside the caller stack. rbp is its
    // base; rsp remains the real stack for signals and the epilogue.
    c.b(&[0x31,0xff]); // xor edi,edi — mmap address NULL
    c.b(&[0xbe,0x88,0x90,0x00,0x00]); // mov esi,0x9088
    c.b(&[0xba,3,0,0,0]); // mov edx,PROT_READ|PROT_WRITE
    c.b(&[0x41,0xba,0x22,0,0,0]); // mov r10d,MAP_PRIVATE|MAP_ANONYMOUS
    c.b(&[0x49,0xc7,0xc0,0xff,0xff,0xff,0xff]); // mov r8,-1
    c.b(&[0x45,0x31,0xc9]); // xor r9d,r9d — offset 0
    c.b(&[0xb8,9,0,0,0,0x0f,0x05]); // mmap
    c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x88],"map_fail");
    c.b(&[0x48,0x89,0xc5]); // mov rbp,rax — private frame base
    // Restore the saved inputs from the original stack. The six saved
    // registers occupy 48 bytes; the input block follows them.
    if at {
        c.b(&[0x48,0x8b,0x7c,0x24,0x58]); // mov rdi,[rsp+88]
        c.b(&[0x48,0x8b,0x74,0x24,0x50]); // mov rsi,[rsp+80]
        c.b(&[0x48,0x8b,0x54,0x24,0x48]); // mov rdx,[rsp+72]
        c.b(&[0x48,0x8b,0x4c,0x24,0x40]); // mov rcx,[rsp+64]
        c.b(&[0x4c,0x8b,0x44,0x24,0x38]); // mov r8,[rsp+56]
        c.b(&[0x4c,0x8b,0x4c,0x24,0x30]); // mov r9,[rsp+48]
    } else {
        c.b(&[0x48,0x8b,0x7c,0x24,0x60]); // mov rdi,[rsp+96]
        c.b(&[0x48,0x8b,0x74,0x24,0x58]); // mov rsi,[rsp+88]
        c.b(&[0x48,0x8b,0x54,0x24,0x50]); // mov rdx,[rsp+80]
        c.b(&[0x48,0x8b,0x4c,0x24,0x48]); // mov rcx,[rsp+72]
        c.b(&[0x4c,0x8b,0x44,0x24,0x40]); // mov r8,[rsp+64]
        c.b(&[0x4c,0x8b,0x4c,0x24,0x38]); // mov r9,[rsp+56]
        c.b(&[0x4c,0x8b,0x54,0x24,0x30]); // mov r10,[rsp+48]
    }
    if at {
        // run_at entry (HostRunAt): rdi = dirfd (-100 AT_FDCWD or
        // [0,INT_MAX]), rsi/rdx = file path view (may be empty — then the
        // child execs the dirfd itself via AT_EMPTY_PATH), rcx/r8 = argv
        // blob view, r9 = packed std fds (in<<42)|(out<<21)|err, each
        // [0,0x1fffff] closed by the gld wrapper. Park the file view and
        // dirfd, remap the shared registers onto the run() layout, unpack
        // the three fds over the slots the standard entry fills from
        // r8/r9/r10, mirror the four state inits, then re-check dirfd
        // before joining the byte-identical run() body at regs_done.
        c.b(&[0x48,0x89,0xbc,0x25,0x70,0x90,0x00,0x00]); // [rbp+0x9070] = dirfd
        c.b(&[0x48,0x89,0xb4,0x25,0x60,0x90,0x00,0x00]); // [rbp+0x9060] = file ptr
        c.b(&[0x48,0x89,0x94,0x25,0x68,0x90,0x00,0x00]); // [rbp+0x9068] = file len
        c.b(&[0x49,0x89,0xf6]); // r14 = file ptr (rsi) — shared path validation
        c.b(&[0x49,0x89,0xd7]); // r15 = file len (rdx)
        c.b(&[0x49,0x89,0xcc]); // r12 = argv ptr (rcx) — modrm cc: reg=001(rcx), rm=100+B(r12)
        c.b(&[0x4d,0x89,0xc5]); // r13 = argv len (r8)
        c.b(&[0x4c,0x89,0xc8]); // rax = r9 (packed fds)
        c.b(&[0x48,0xc1,0xe8,42]); // >>42 (in)
        c.b(&[0x25,0xff,0xff,0x1f,0x00]); // &0x1fffff
        c.b(&[0x48,0x89,0x84,0x25,0x20,0x90,0x00,0x00]); // [rbp+0x9020] = in
        c.b(&[0x4c,0x89,0xc8]); // rax = r9
        c.b(&[0x48,0xc1,0xe8,21]); // >>21 (out)
        c.b(&[0x25,0xff,0xff,0x1f,0x00]);
        c.b(&[0x48,0x89,0x84,0x25,0x28,0x90,0x00,0x00]); // [rbp+0x9028] = out
        c.b(&[0x4c,0x89,0xc8]); // rax = r9
        c.b(&[0x25,0xff,0xff,0x1f,0x00]); // &0x1fffff (err, low21)
        c.b(&[0x48,0x89,0x84,0x25,0x30,0x90,0x00,0x00]); // [rbp+0x9030] = err
        c.b(&[0x48,0xc7,0x84,0x25,0x08,0x90,0x00,0x00,0xff,0xff,0xff,0xff]);
        c.b(&[0x48,0xc7,0x84,0x25,0x10,0x90,0x00,0x00,0xff,0xff,0xff,0xff]);
        c.b(&[0xc7,0x84,0x25,0x18,0x90,0x00,0x00,0xff,0xff,0xff,0xff]);
        c.b(&[0x48,0xc7,0x84,0x25,0x58,0x90,0x00,0x00,0x00,0x00,0x00,0x00]);
        // dirfd closed domain: -100 (AT_FDCWD) or [0, INT_MAX].
        c.b(&[0x48,0x83,0xff,0x9c]); // cmp rdi,-100
        c.b(&[0x74,0x16]); // je dirfd_ok: skip test(3)+js(6)+cmp(7)+ja(6)
        c.b(&[0x48,0x85,0xff]); // test rdi,rdi
        c.branch(&[0x0f,0x88],"invalid");
        c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]); // cmp rdi,INT_MAX
        c.branch(&[0x0f,0x87],"invalid");
        c.branch(&[0xe9],"regs_done");
    } else {
        c.b(&[0x49,0x89,0xfe]); // mov    r14,rdi
        c.b(&[0x49,0x89,0xf7]); // mov    r15,rsi
        c.b(&[0x49,0x89,0xd4]); // mov    r12,rdx
        c.b(&[0x49,0x89,0xcd]); // mov    r13,rcx
        c.b(&[0x4c,0x89,0x84,0x25,0x20,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9020],r8
        c.b(&[0x4c,0x89,0x8c,0x25,0x28,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9028],r9
        c.b(&[0x4c,0x89,0x94,0x25,0x30,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9030],r10
        c.b(&[0x48,0xc7,0x84,0x25,0x08,0x90,0x00,0x00,0xff,0xff,0xff,0xff]); // mov    QWORD PTR [rbp+0x9008],0xffffffffffffffff
        c.b(&[0x48,0xc7,0x84,0x25,0x10,0x90,0x00,0x00,0xff,0xff,0xff,0xff]); // mov    QWORD PTR [rbp+0x9010],0xffffffffffffffff
        c.b(&[0xc7,0x84,0x25,0x18,0x90,0x00,0x00,0xff,0xff,0xff,0xff]); // mov    DWORD PTR [rbp+0x9018],0xffffffff
        c.b(&[0x48,0xc7,0x84,0x25,0x58,0x90,0x00,0x00,0x00,0x00,0x00,0x00]); // mov    QWORD PTR [rbp+0x9058],0x0
    }
    c.label("regs_done");
    c.b(&[0x49,0x81,0xff,0xff,0x0f,0x00,0x00]); // cmp    r15,0xfff
    c.branch(&[0x0f,0x87],"too_long"); // ja     350 <too_long>
    c.b(&[0x4d,0x85,0xed]); // test   r13,r13
    c.branch(&[0x0f,0x84],"invalid"); // je     362 <invalid>
    c.b(&[0x49,0x81,0xfd,0x00,0x00,0x01,0x00]); // cmp    r13,0x10000
    c.branch(&[0x0f,0x87],"too_big"); // ja     359 <too_big>
    c.b(&[0x43,0x80,0x7c,0x2c,0xff,0x00]); // cmp    BYTE PTR [r12+r13*1-0x1],0x0
    c.branch(&[0x0f,0x85],"invalid"); // jne    362 <invalid>
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("path_copy");
    c.b(&[0x4c,0x39,0xfb]); // cmp    rbx,r15
    c.branch(&[0x0f,0x84],"path_done"); // je     ae <path_done>
    c.b(&[0x41,0x8a,0x04,0x1e]); // mov    al,BYTE PTR [r14+rbx*1]
    c.b(&[0x84,0xc0]); // test   al,al
    c.branch(&[0x0f,0x84],"invalid"); // je     362 <invalid>
    c.b(&[0x88,0x44,0x1d,0x00]); // mov    BYTE PTR [rbp+rbx*1],al
    c.b(&[0x48,0xff,0xc3]); // inc    rbx
    c.branch(&[0xe9],"path_copy"); // jmp    95 <path_copy>
    c.label("path_done");
    c.b(&[0xc6,0x44,0x1d,0x00,0x00]); // mov    BYTE PTR [rbp+rbx*1],0x0
    c.b(&[0x4c,0x89,0xa4,0x25,0x00,0x10,0x00,0x00]); // mov    QWORD PTR [rbp+0x1000],r12
    c.b(&[0x41,0xbb,0x01,0x00,0x00,0x00]); // mov    r11d,0x1
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("args_scan");
    c.b(&[0x41,0x80,0x3c,0x1c,0x00]); // cmp    BYTE PTR [r12+rbx*1],0x0
    c.branch(&[0x0f,0x85],"next_byte"); // jne    eb <next_byte>
    c.b(&[0x48,0x8d,0x43,0x01]); // lea    rax,[rbx+0x1]
    c.b(&[0x4c,0x39,0xe8]); // cmp    rax,r13
    c.branch(&[0x0f,0x84],"args_done"); // je     f0 <args_done>
    c.b(&[0x41,0x81,0xfb,0x00,0x10,0x00,0x00]); // cmp    r11d,0x1000
    c.branch(&[0x0f,0x83],"too_big"); // jae    359 <too_big>
    c.b(&[0x49,0x8d,0x04,0x04]); // lea    rax,[r12+rax*1]
    c.b(&[0x4a,0x89,0x84,0xdd,0x00,0x10,0x00,0x00]); // mov    QWORD PTR [rbp+r11*8+0x1000],rax
    c.b(&[0x41,0xff,0xc3]); // inc    r11d
    c.label("next_byte");
    c.b(&[0x48,0xff,0xc3]); // inc    rbx
    c.branch(&[0xe9],"args_scan"); // jmp    c1 <args_scan>
    c.label("args_done");
    c.b(&[0x4a,0xc7,0x84,0xdd,0x00,0x10,0x00,0x00,0x00,0x00,0x00,0x00]); // mov    QWORD PTR [rbp+r11*8+0x1000],0x0
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("validate_fd");
    c.b(&[0x48,0x8b,0xbc,0xdd,0x20,0x90,0x00,0x00]); // mov    rdi,QWORD PTR [rbp+rbx*8+0x9020]
    c.b(&[0x48,0x81,0xff,0xff,0xff,0xff,0x7f]); // cmp    rdi,0x7fffffff
    c.branch(&[0x0f,0x87],"bad_fd"); // ja     347 <bad_fd>
    c.label("validate_retry");
    c.b(&[0xbe,0x01,0x00,0x00,0x00]); // mov    esi,0x1
    c.b(&[0x31,0xd2]); // xor    edx,edx
    c.b(&[0xb8,0x48,0x00,0x00,0x00]); // mov    eax,0x48
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"validate_retry"); // je     113 <validate_retry>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"error"); // js     369 <error>
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x03]); // cmp    ebx,0x3
    c.branch(&[0x0f,0x82],"validate_fd"); // jb     fe <validate_fd>
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("duplicate_fd");
    c.b(&[0x48,0x8b,0xbc,0xdd,0x20,0x90,0x00,0x00]); // mov    rdi,QWORD PTR [rbp+rbx*8+0x9020]
    c.label("duplicate_retry");
    c.b(&[0xbe,0x06,0x04,0x00,0x00]); // mov    esi,0x406
    c.b(&[0xba,0x03,0x00,0x00,0x00]); // mov    edx,0x3
    c.b(&[0xb8,0x48,0x00,0x00,0x00]); // mov    eax,0x48
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"duplicate_retry"); // je     141 <duplicate_retry>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"error"); // js     369 <error>
    c.b(&[0x89,0x84,0x9d,0x10,0x90,0x00,0x00]); // mov    DWORD PTR [rbp+rbx*4+0x9010],eax
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x03]); // cmp    ebx,0x3
    c.branch(&[0x0f,0x82],"duplicate_fd"); // jb     139 <duplicate_fd>
    c.b(&[0x48,0x8d,0xbc,0x25,0x08,0x90,0x00,0x00]); // lea    rdi,[rbp+0x9008]
    c.b(&[0xbe,0x00,0x00,0x08,0x00]); // mov    esi,0x80000
    c.b(&[0xb8,0x25,0x01,0x00,0x00]); // mov    eax,0x125
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"error"); // js     369 <error>
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("relocate_pipe");
    c.b(&[0x8b,0xbc,0x9d,0x08,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+rbx*4+0x9008]
    c.b(&[0x83,0xff,0x03]); // cmp    edi,0x3
    c.branch(&[0x0f,0x83],"relocated"); // jae    1ce <relocated>
    c.b(&[0x41,0x89,0xfc]); // mov    r12d,edi
    c.label("relocate_retry");
    c.b(&[0xbe,0x06,0x04,0x00,0x00]); // mov    esi,0x406
    c.b(&[0xba,0x03,0x00,0x00,0x00]); // mov    edx,0x3
    c.b(&[0xb8,0x48,0x00,0x00,0x00]); // mov    eax,0x48
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"relocate_retry"); // je     19d <relocate_retry>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"error"); // js     369 <error>
    c.b(&[0x89,0x84,0x9d,0x08,0x90,0x00,0x00]); // mov    DWORD PTR [rbp+rbx*4+0x9008],eax
    c.b(&[0x44,0x89,0xe7]); // mov    edi,r12d
    c.b(&[0xb8,0x03,0x00,0x00,0x00]); // mov    eax,0x3
    c.b(&[0x0f,0x05]); // syscall
    c.label("relocated");
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x02]); // cmp    ebx,0x2
    c.branch(&[0x0f,0x82],"relocate_pipe"); // jb     18e <relocate_pipe>
    c.b(&[0xb8,0x39,0x00,0x00,0x00]); // mov    eax,0x39
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"error"); // js     369 <error>
    c.branch(&[0x0f,0x84],"child"); // je     2b8 <child>
    c.b(&[0x48,0x89,0x84,0x25,0x40,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9040],rax
    c.b(&[0x48,0xc7,0x84,0x25,0x38,0x90,0x00,0x00,0x00,0x00,0x00,0x00]); // mov    QWORD PTR [rbp+0x9038],0x0
    c.b(&[0xbb,0x01,0x00,0x00,0x00]); // mov    ebx,0x1
    c.label("parent_close");
    c.b(&[0x8b,0xbc,0x9d,0x08,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+rbx*4+0x9008]
    c.b(&[0xb8,0x03,0x00,0x00,0x00]); // mov    eax,0x3
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x05]); // cmp    ebx,0x5
    c.branch(&[0x0f,0x82],"parent_close"); // jb     204 <parent_close>
    c.label("parent_read");
    c.b(&[0x8b,0xbc,0x25,0x08,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+0x9008]
    c.b(&[0x48,0x8d,0xb4,0x25,0x50,0x90,0x00,0x00]); // lea    rsi,[rbp+0x9050]
    c.b(&[0xba,0x04,0x00,0x00,0x00]); // mov    edx,0x4
    c.b(&[0x31,0xc0]); // xor    eax,eax
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"parent_read"); // je     219 <parent_read>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x84],"parent_read_done"); // je     260 <parent_read_done>
    c.branch(&[0x0f,0x88],"parent_read_error"); // js     258 <parent_read_error>
    c.b(&[0x48,0x83,0xf8,0x04]); // cmp    rax,0x4
    c.branch(&[0x0f,0x85],"short_error"); // jne    251 <short_error>
    c.b(&[0x48,0x63,0x84,0x25,0x50,0x90,0x00,0x00]); // movsxd rax,DWORD PTR [rbp+0x9050]
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"parent_read_error"); // js     258 <parent_read_error>
    c.label("short_error");
    c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]); // mov    rax,0xfffffffffffffffb
    c.label("parent_read_error");
    c.b(&[0x48,0x89,0x84,0x25,0x38,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9038],rax
    c.label("parent_read_done");
    c.b(&[0x8b,0xbc,0x25,0x08,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+0x9008]
    c.b(&[0xb8,0x03,0x00,0x00,0x00]); // mov    eax,0x3
    c.b(&[0x0f,0x05]); // syscall
    c.label("parent_wait");
    c.b(&[0x48,0x8b,0xbc,0x25,0x40,0x90,0x00,0x00]); // mov    rdi,QWORD PTR [rbp+0x9040]
    c.b(&[0x48,0x8d,0xb4,0x25,0x48,0x90,0x00,0x00]); // lea    rsi,[rbp+0x9048]
    c.b(&[0x31,0xd2]); // xor    edx,edx
    c.b(&[0x45,0x31,0xd2]); // xor    r10d,r10d
    c.b(&[0xb8,0x3d,0x00,0x00,0x00]); // mov    eax,0x3d
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"parent_wait"); // je     26e <parent_wait>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"wait_failed"); // js     29c <wait_failed>
    c.b(&[0x8b,0x84,0x25,0x48,0x90,0x00,0x00]); // mov    eax,DWORD PTR [rbp+0x9048]
    c.label("wait_failed");
    c.b(&[0x48,0x83,0xbc,0x25,0x38,0x90,0x00,0x00,0x00]); // cmp    QWORD PTR [rbp+0x9038],0x0
    c.branch(&[0x0f,0x84],"finish"); // je     395 <finish>
    c.b(&[0x48,0x8b,0x84,0x25,0x38,0x90,0x00,0x00]); // mov    rax,QWORD PTR [rbp+0x9038]
    c.branch(&[0xe9],"finish"); // jmp    395 <finish>
    c.label("child");
    c.b(&[0xbf,0x03,0x00,0x00,0x00]); // mov    edi,0x3
    c.b(&[0xbe,0xff,0xff,0xff,0xff]); // mov    esi,0xffffffff
    c.b(&[0xba,0x04,0x00,0x00,0x00]); // mov    edx,0x4
    c.b(&[0xb8,0xb4,0x01,0x00,0x00]); // mov    eax,0x1b4
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"child_error"); // js     311 <child_error>
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("child_dup");
    c.b(&[0x8b,0xbc,0x9d,0x10,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+rbx*4+0x9010]
    c.b(&[0x89,0xde]); // mov    esi,ebx
    c.b(&[0xb8,0x21,0x00,0x00,0x00]); // mov    eax,0x21
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"child_dup"); // je     2d5 <child_dup>
    c.b(&[0x48,0x85,0xc0]); // test   rax,rax
    c.branch(&[0x0f,0x88],"child_error"); // js     311 <child_error>
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x03]); // cmp    ebx,0x3
    c.branch(&[0x0f,0x82],"child_dup"); // jb     2d5 <child_dup>
    if at {
        // run_at exec: execveat(322) with the caller's dirfd (parked at
        // [rbp+0x9070]), pathname = the file view at [rbp+0x9060] (an
        // empty path selects AT_EMPTY_PATH so the kernel execs the dirfd
        // itself — the memfd/fd use case), argv at [rbp+0x1000] (built by
        // the shared blob scan), envp = the NULL slot at [rbp+0x9058].
        // The result falls through to the shared child_error report.
        c.b(&[0x48,0x8b,0xbc,0x25,0x70,0x90,0x00,0x00]); // mov rdi,[rbp+0x9070] dirfd
        c.b(&[0x48,0x89,0xee]); // rsi = [rbp] NUL-terminated path copy
        c.b(&[0x48,0x8d,0x94,0x25,0x00,0x10,0x00,0x00]); // lea rdx,[rbp+0x1000] argv
        c.b(&[0x4c,0x8d,0x94,0x25,0x58,0x90,0x00,0x00]); // lea r10,[rbp+0x9058] envp
        c.b(&[0x45,0x31,0xc0]); // xor r8d,r8d flags =0
        c.b(&[0x8a,0x06]); // mov al,[rsi]
        c.b(&[0x84,0xc0]); // test al,al
        c.b(&[0x75,0x06]); // jne skip (mov r8d,0x1000 is6 bytes)
        c.b(&[0x41,0xb8,0x00,0x10,0x00,0x00]); // mov r8d,0x1000 (AT_EMPTY_PATH)
        c.b(&[0xb8,0x42,0x01,0x00,0x00]); // mov eax,322 (execveat)
        c.b(&[0x0f,0x05]);
    } else {
        c.b(&[0x48,0x89,0xef]); // mov    rdi,rbp
        c.b(&[0x48,0x8d,0xb4,0x25,0x00,0x10,0x00,0x00]); // lea    rsi,[rbp+0x1000]
        c.b(&[0x48,0x8d,0x94,0x25,0x58,0x90,0x00,0x00]); // lea    rdx,[rbp+0x9058]
        c.b(&[0xb8,0x3b,0x00,0x00,0x00]); // mov    eax,0x3b
        c.b(&[0x0f,0x05]); // syscall
    }
    c.label("child_error");
    c.b(&[0x89,0x84,0x25,0x50,0x90,0x00,0x00]); // mov    DWORD PTR [rbp+0x9050],eax
    c.label("child_report");
    c.b(&[0x8b,0xbc,0x25,0x0c,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+0x900c]
    c.b(&[0x48,0x8d,0xb4,0x25,0x50,0x90,0x00,0x00]); // lea    rsi,[rbp+0x9050]
    c.b(&[0xba,0x04,0x00,0x00,0x00]); // mov    edx,0x4
    c.b(&[0xb8,0x01,0x00,0x00,0x00]); // mov    eax,0x1
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x48,0x83,0xf8,0xfc]); // cmp    rax,0xfffffffffffffffc
    c.branch(&[0x0f,0x84],"child_report"); // je     318 <child_report>
    c.b(&[0xbf,0x7f,0x00,0x00,0x00]); // mov    edi,0x7f
    c.b(&[0xb8,0xe7,0x00,0x00,0x00]); // mov    eax,0xe7
    c.b(&[0x0f,0x05]); // syscall
    c.b(&[0x0f,0x0b]); // ud2
    c.label("bad_fd");
    c.b(&[0x48,0xc7,0xc0,0xf7,0xff,0xff,0xff]); // mov    rax,0xfffffffffffffff7
    c.branch(&[0xe9],"error"); // jmp    369 <error>
    c.label("too_long");
    c.b(&[0x48,0xc7,0xc0,0xdc,0xff,0xff,0xff]); // mov    rax,0xffffffffffffffdc
    c.branch(&[0xe9],"error"); // jmp    369 <error>
    c.label("too_big");
    c.b(&[0x48,0xc7,0xc0,0xf9,0xff,0xff,0xff]); // mov    rax,0xfffffffffffffff9
    c.branch(&[0xe9],"error"); // jmp    369 <error>
    c.label("invalid");
    c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]); // mov    rax,0xffffffffffffffea
    c.label("error");
    c.b(&[0x48,0x89,0x84,0x25,0x38,0x90,0x00,0x00]); // mov    QWORD PTR [rbp+0x9038],rax
    c.b(&[0x31,0xdb]); // xor    ebx,ebx
    c.label("cleanup");
    c.b(&[0x8b,0xbc,0x9d,0x08,0x90,0x00,0x00]); // mov    edi,DWORD PTR [rbp+rbx*4+0x9008]
    c.b(&[0x83,0xff,0xff]); // cmp    edi,0xffffffff
    c.branch(&[0x0f,0x84],"cleanup_next"); // je     386 <cleanup_next>
    c.b(&[0xb8,0x03,0x00,0x00,0x00]); // mov    eax,0x3
    c.b(&[0x0f,0x05]); // syscall
    c.label("cleanup_next");
    c.b(&[0xff,0xc3]); // inc    ebx
    c.b(&[0x83,0xfb,0x05]); // cmp    ebx,0x5
    c.branch(&[0x0f,0x82],"cleanup"); // jb     373 <cleanup>
    c.b(&[0x48,0x8b,0x84,0x25,0x38,0x90,0x00,0x00]); // mov    rax,QWORD PTR [rbp+0x9038]
    c.label("finish");
    c.b(&[0x49,0x89,0xc7]); // mov r15,rax — preserve the primary result
    c.b(&[0x48,0x89,0xef]); // mov rdi,rbp
    c.b(&[0xbe,0x88,0x90,0x00,0x00]); // mov esi,0x9088
    c.b(&[0xb8,11,0,0,0,0x0f,0x05]); // munmap(frame,0x9088)
    c.b(&[0x48,0x85,0xc0]);c.branch(&[0x0f,0x84],"unmapped");
    c.b(&[0x4d,0x85,0xff]);c.branch(&[0x0f,0x88],"unmapped");
    // A cleanup error is reported only when there is no primary error.
    c.b(&[0x49,0x89,0xc7]); // mov r15,rax
    c.label("unmapped");
    c.b(&[0x4c,0x89,0xf8]); // mov rax,r15
    c.branch(&[0xe9],"restore");
    c.label("map_fail");
    c.branch(&[0xe9],"restore"); // rax is the mmap -errno
    c.label("restore");
    c.b(&[0x41,0x5f]); // pop    r15
    c.b(&[0x41,0x5e]); // pop    r14
    c.b(&[0x41,0x5d]); // pop    r13
    c.b(&[0x41,0x5c]); // pop    r12
    c.b(&[0x5d]); // pop    rbp
    c.b(&[0x5b]); // pop    rbx
    c.b(&[0x48,0x83,0xc4,input_bytes as u8]); // add rsp,input_bytes
    c.b(&[0xc3]); // ret
    c.end()
}

#[cfg(all(test,target_os="linux",target_arch="x86_64"))]
mod scoped_wait_tests {
    fn run(mut cmd:std::process::Command)->std::process::Output {
        use std::{process::Stdio,time::{Duration,Instant}};
        let mut child=cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let start=Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {return child.wait_with_output().unwrap();}
            if start.elapsed()>Duration::from_secs(15) {
                let _=child.kill();let output=child.wait_with_output().unwrap();
                panic!("native runtime helper test timed out: {output:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn internal_scope_helpers_are_not_source_intrinsics() {
        for name in ["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                     "__rt_scope_word_store","__rt_scope_word_cas","__rt_scope_word_wait",
                     "__rt_scope_word_wake","__rt_scope_wait_exact","__rt_scope_wait_all",
                     "__rt_scope_fork_registered","__rt_scope_sigchld_safe",
                     "__rt_scope_clone_pidfd_registered","__rt_scope_wait_pidfd_exact","__rt_scope_wait_pidfd_all",
                     "__rt_scope_word_create_checked","__rt_scope_word_drop_checked","__rt_scope_join_and_drop",
                     "__rt_scope_start_workers","__rt_scope_run_joined","__rt_scope_execute_private",
                     "__rt_scope_close_pidfds","__rt_scope_start_workers_pidfd",
                     "__rt_scope_run_joined_pidfd","__rt_scope_execute_private_pidfd"] {
            let src=format!("fn main()->int {{return {name}(0)}}");
            let result=crate::compile_source_with_options(&src,crate::ast::TargetOs::LinuxX86_64,
                crate::cpu::CpuFeatures::baseline(),crate::ast::OptTier::O0,None);
            assert!(result.is_err(),"{name} must not be a source-level call");
        }
    }
    #[test]
    fn clone_time_pidfd_preserves_child_identity_and_never_accepts_echild() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_pidfd_native.py"));
        for name in ["__rt_scope_clone_pidfd_registered","__rt_scope_wait_pidfd_exact","__rt_scope_wait_pidfd_all"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        // The Python fixture itself uses a bounded alarm, not sleep polling.
        let output=cmd.output().unwrap();
        if output.status.code()==Some(77) {
            eprintln!("pidfd native evidence skipped: {}",String::from_utf8_lossy(&output.stdout));
        } else {
            assert!(output.status.success(),"pidfd native: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
    }
    #[test]
    fn pidfd_faults_do_not_turn_unwritten_or_stale_status_into_join() {
        use std::fmt::Write;
        let mut bytes=Vec::new();
        for name in ["__rt_scope_clone_pidfd_registered","__rt_scope_wait_pidfd_exact"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            bytes.push(hex);
        }
        let mut table_hex=String::new();
        for b in super::helper("__rt_scope_wait_pidfd_all") {write!(&mut table_hex,"{b:02x}").unwrap();}
        for mode in ["clone_unwritten","clone_wide","clone_wide_fd","clone_error","wait_unwritten","wait_partial","wait_eintr_stale","wait_positive","wait_error","wait_wrong_pid","wait_bad_signo","wait_bad_code","wait_bad_status","wait_table_unwritten"] {
            let output=std::process::Command::new("python3")
                .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/linux_scope_pidfd_fault.py"))
                .args(&bytes).arg(mode).arg(&table_hex).output().unwrap();
            if output.status.code()==Some(77) {
                eprintln!("pidfd {mode} fault evidence skipped: {}",String::from_utf8_lossy(&output.stdout));
            } else {
                assert!(output.status.success(),"pidfd {mode} fault: stdout={} stderr={}",
                    String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
            }
        }
    }
    #[test]
    fn private_complete_scope_handles_lifecycle_and_fail_stops_on_uncertain_cleanup() {
        use std::fmt::Write;
        let mut hex=String::new();
        for b in super::helper("__rt_scope_execute_private") {write!(&mut hex,"{b:02x}").unwrap();}
        let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support");
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(root.join("linux_scope_execute_native.py")).arg(&hex);
        let output=run(cmd);
        assert!(output.status.success(),"native complete scope: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        let mut mutex=std::process::Command::new("python3");
        mutex.arg(root.join("linux_scope_execute_mutex_native.py")).arg(&hex);
        for name in ["__rt_scope_word_load","__rt_scope_word_store","__rt_scope_word_cas",
                     "__rt_scope_word_wait","__rt_scope_word_wake"] {
            let mut code=String::new();
            for b in super::helper(name) {write!(&mut code,"{b:02x}").unwrap();}
            mutex.arg(code);
        }
        let output=run(mutex);
        assert!(output.status.success(),"complete scope mutex: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        for (mode,index) in [("map",None),("start",Some(0)),("start",Some(1)),("start",Some(2)),
            ("start",Some(3)),("join",None),("double",None),("unmap",None),("eintr",None),
            ("sigpositive",None),("sigerror",None),("sigzero",None),("sighandler",None),("sigflags",None)] {
            let mut cmd=std::process::Command::new("python3");
            cmd.arg(root.join("linux_scope_execute_fault.py")).arg(&hex).arg(mode);
            if let Some(index)=index {cmd.arg(index.to_string());}
            let output=run(cmd);
            assert!(output.status.success(),"complete scope {mode} {index:?}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
    }
    #[test]
    fn pidfd_complete_scope_joins_closes_and_fail_stops_on_unknown_lifecycle() {
        use std::fmt::Write;
        let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support");
        let mut execute_hex=String::new();
        for b in super::helper("__rt_scope_execute_private_pidfd") {write!(&mut execute_hex,"{b:02x}").unwrap();}
        // Native lifecycle: value contracts, descriptor accounting after
        // every successful run, abnormal-exit fail-stop (103, deliberately
        // stricter than the waitpid composition's -EIO return), unrelated
        // child isolation, fd-0 reuse and SIGCHLD policy. A kernel without
        // clone(CLONE_PIDFD)/waitid(P_PIDFD) skips (77); it never passes.
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(root.join("linux_scope_execute_pidfd_native.py")).arg(&execute_hex);
        let output=run(cmd);
        if output.status.code()==Some(77) {
            eprintln!("pidfd composition native evidence skipped: {}",String::from_utf8_lossy(&output.stdout));
            return;
        }
        assert!(output.status.success(),"pidfd native scope: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        // Injected clone/waitid/close/unmap/sigaction results through the
        // whole composition: partial start cleans up, unresolved records
        // and failed closes fail-stop (103), unmap failure fail-stops (104).
        for (mode,index) in [("map",None),("start",Some(0)),("start",Some(1)),("start",Some(2)),
            ("start",Some(3)),("join",None),("double",None),("eintr",None),("unresolved",None),
            ("closefault",None),("unmap",None),("sigpositive",None),("sigerror",None),
            ("sigzero",None),("sighandler",None),("sigflags",None)] {
            let mut cmd=std::process::Command::new("python3");
            cmd.arg(root.join("linux_scope_execute_pidfd_fault.py")).arg(&execute_hex).arg(mode);
            if let Some(index)=index {cmd.arg(index.to_string());}
            let output=run(cmd);
            assert!(output.status.success(),"pidfd scope {mode} {index:?}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
        // Zero-address allocation cleanup path of the pidfd composition.
        let mut new_hex=String::new();
        for b in super::helper("__rt_scope_word_new") {write!(&mut new_hex,"{b:02x}").unwrap();}
        let mut create_hex=String::new();
        for b in super::helper("__rt_scope_word_create_checked") {write!(&mut create_hex,"{b:02x}").unwrap();}
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(root.join("linux_scope_zero_map_fault.py")).arg(&new_hex).arg(&create_hex).arg(&execute_hex);
        let output=run(cmd);
        assert!(output.status.success(),"pidfd zero-map: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        // Descriptor-cleanup helper contract: whole-table validation before
        // any close, close-once with slot reset, EBADF retention, forged
        // PID/fd rejection, and an unknown-lifecycle pair never closed.
        let mut close_hex=String::new();
        for b in super::helper("__rt_scope_close_pidfds") {write!(&mut close_hex,"{b:02x}").unwrap();}
        let mut clone_hex=String::new();
        for b in super::helper("__rt_scope_clone_pidfd_registered") {write!(&mut clone_hex,"{b:02x}").unwrap();}
        let mut join_hex=String::new();
        for b in super::helper("__rt_scope_wait_pidfd_all") {write!(&mut join_hex,"{b:02x}").unwrap();}
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(root.join("linux_scope_close_pidfds_native.py")).arg(&close_hex).arg(&clone_hex).arg(&join_hex);
        let output=run(cmd);
        if output.status.code()==Some(77) {
            eprintln!("pidfd close evidence skipped: {}",String::from_utf8_lossy(&output.stdout));
        } else {
            assert!(output.status.success(),"pidfd close: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
    }
    #[test]
    fn scoped_zero_address_mapping_requires_cleanup_or_fail_stop() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_zero_map_fault.py"));
        for name in ["__rt_scope_word_new","__rt_scope_word_create_checked","__rt_scope_execute_private"] {
            let mut hex=String::new();
            for byte in super::helper(name) {write!(&mut hex,"{byte:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn shared_word_futex_helpers_work_across_processes() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_word_native.py"));
        for name in ["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                     "__rt_scope_word_store","__rt_scope_word_wait","__rt_scope_word_wake",
                     "__rt_scope_word_cas","__rt_scope_word_create_checked","__rt_scope_word_drop_checked"] {
            let bytes=super::helper(name);
            let mut hex=String::with_capacity(bytes.len()*2);
            for b in bytes {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn wait_all_tracks_only_successful_exact_joins() {
        use std::fmt::Write;
        let bytes=super::helper("__rt_scope_wait_all");
        let mut hex=String::with_capacity(bytes.len()*2);
        for b in bytes {write!(&mut hex,"{b:02x}").unwrap();}
        let mut fork_hex=String::new();
        for b in super::helper("__rt_scope_fork_registered") {write!(&mut fork_hex,"{b:02x}").unwrap();}
        let mut signal_hex=String::new();
        for b in super::helper("__rt_scope_sigchld_safe") {write!(&mut signal_hex,"{b:02x}").unwrap();}
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_wait_all_native.py")).arg(hex).arg(fork_hex).arg(signal_hex);
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn futex_wait_and_wake_use_shared_operations_and_do_not_retry_eintr() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_futex_fault.py"));
        for name in ["__rt_scope_word_new","__rt_scope_word_wait","__rt_scope_word_wake","__rt_scope_word_free"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn fixed_worker_start_registers_children_and_propagates_failure() {
        use std::fmt::Write;
        let fault_names=&["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
            "__rt_scope_start_workers","__rt_scope_join_and_drop"][..];
        let run_fault_names=&["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
            "__rt_scope_run_joined","__rt_scope_join_and_drop"][..];
        for (script,names,fail_index) in [
            ("linux_scope_start_native.py",&["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                "__rt_scope_start_workers","__rt_scope_wait_all","__rt_scope_join_and_drop","__rt_scope_run_joined"][..],None),
            ("linux_scope_start_mutex_native.py",&["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                "__rt_scope_word_store","__rt_scope_word_cas","__rt_scope_word_wait","__rt_scope_word_wake",
                "__rt_scope_run_joined"][..],None),
            ("linux_scope_start_fault.py",fault_names,Some(0)),
            ("linux_scope_start_fault.py",fault_names,Some(1)),
            ("linux_scope_start_fault.py",fault_names,Some(2)),
            ("linux_scope_start_fault.py",fault_names,Some(3)),
            ("linux_scope_run_start_fault.py",run_fault_names,Some(0)),
            ("linux_scope_run_start_fault.py",run_fault_names,Some(1)),
            ("linux_scope_run_start_fault.py",run_fault_names,Some(2)),
            ("linux_scope_run_start_fault.py",run_fault_names,Some(3)),
            ("linux_scope_run_double_fault.py",run_fault_names,None),
            ("linux_scope_run_join_fault.py",&["__rt_scope_word_new","__rt_scope_word_load","__rt_scope_run_joined",
                "__rt_scope_join_and_drop"][..],None),
            ("linux_scope_gate_wake_fault.py",fault_names,None),
            ("linux_scope_start_parent_death.py",&["__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                "__rt_scope_start_workers"][..],None),
        ] {
            let mut cmd=std::process::Command::new("python3");
            cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support").join(script));
            for name in names {
                let mut hex=String::new();
                for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
                cmd.arg(hex);
            }
            if let Some(index)=fail_index {cmd.arg(index.to_string());}
            let output=run(cmd);
            assert!(output.status.success(),"{script} {fail_index:?}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
    }
    #[test]
    fn joined_owner_is_released_only_after_successful_exact_joins() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_join_drop_native.py"));
        for name in ["__rt_scope_word_new","__rt_scope_word_load","__rt_scope_word_free",
                     "__rt_scope_fork_registered","__rt_scope_join_and_drop"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn exact_wait_rejects_substituted_pid_without_status_write() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_exact_unwritten.py"));
        let mut hex=String::new();
        for b in super::helper("__rt_scope_wait_exact") {write!(&mut hex,"{b:02x}").unwrap();}
        cmd.arg(hex);
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn injected_join_failure_retains_pid_and_owner_for_retry() {
        use std::fmt::Write;
        for mode in ["echild","zero_pid","wrong_pid","stopped","continued","exact_unwritten","eintr_then_unwritten"] {
            let mut cmd=std::process::Command::new("python3");
            cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/support/linux_scope_join_fault.py")).arg(mode);
            for name in ["__rt_scope_word_new","__rt_scope_word_load","__rt_scope_fork_registered",
                         "__rt_scope_join_and_drop"] {
                let mut hex=String::new();
                for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
                cmd.arg(hex);
            }
            let output=run(cmd);
            assert!(output.status.success(),"{mode}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
        }
    }
    #[test]
    fn registered_participants_share_wake_join_then_release() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_lifecycle_native.py"));
        for name in ["__rt_scope_sigchld_safe","__rt_scope_fork_registered","__rt_scope_join_and_drop",
                     "__rt_scope_word_new","__rt_scope_word_free","__rt_scope_word_load",
                     "__rt_scope_word_store","__rt_scope_word_cas","__rt_scope_word_wait","__rt_scope_word_wake"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn checked_owner_preserves_owner_on_injected_unmap_failure() {
        use std::fmt::Write;
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_owner_fault.py"));
        for name in ["__rt_scope_word_new","__rt_scope_word_create_checked",
                     "__rt_scope_word_drop_checked","__rt_scope_word_load","__rt_scope_join_and_drop"] {
            let mut hex=String::new();
            for b in super::helper(name) {write!(&mut hex,"{b:02x}").unwrap();}
            cmd.arg(hex);
        }
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn registered_fork_failure_leaves_no_phantom_child() {
        use std::fmt::Write;
        let mut hex=String::new();
        for b in super::helper("__rt_scope_fork_registered") {write!(&mut hex,"{b:02x}").unwrap();}
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_fork_fault.py")).arg(hex);
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
    #[test]
    fn exact_wait_preserves_other_children_and_retries_signal() {
        use std::fmt::Write;
        let bytes=super::helper("__rt_scope_wait_exact");
        let mut hex=String::with_capacity(bytes.len()*2);
        for b in bytes {write!(&mut hex,"{b:02x}").unwrap();}
        let script=std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/linux_scope_wait_native.py");
        let mut cmd=std::process::Command::new("python3");
        cmd.arg(script).arg(hex);
        let output=run(cmd);
        assert!(output.status.success(),"stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
    }
}


