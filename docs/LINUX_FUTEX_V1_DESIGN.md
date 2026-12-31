# Linux futex v1: prerequisites and open design

Status: **no typed futex API is implemented or exposed**. Internal x86-64
runtime building blocks and native tests are present. Two internal forms are
admitted by mandatory verification — the complete-scope execute form and the
bounded owner form (create/run/drop) documented below — and both establish
compiler-side guarantees only; neither creates a source-level or public
capability. This note records the remaining compiler, ownership and
lifecycle work.

## Current boundary

* `MappedPages` is an opaque linear owner of a private anonymous mapping. It
  provides byte access, not a shareable four-byte atomic object. Its lifetime
  rules do not establish that concurrent waiters have stopped before unmap.
* The Linux x86-64 parallel runtime (`src/par_threads_x86.rs`) forks processes
  and uses a `MAP_SHARED` region for deterministic partial results. `par_for`
  forbids shared mutable state (`docs/SPEC.md`). In addition, the existing
  `std.sched.mmap`, `fork`, `wait`, `load` and `store` primitives **are callable
  from source** and accept or return raw integers (see the phase-6 tests in
  `tests/compiler_tests.rs`). They are not an ownership contract. In
  particular, an untracked `fork` could copy a future scoped capability into
  a child outside the scope's participant list, and raw stores can access an
  integer address without the atomic-only rules of a futex word.
* Existing atomic buffer operations do not by themselves create a stable,
  independently shareable futex capability or establish cross-process lifetime.
  Neither a copied FD nor an integer address supplies those properties.

A linear opaque `FutexWord` alone is insufficient: if it cannot be shared it
cannot express useful wait/wake between participants, while duplicating it
without a participant and reclamation model permits an unmap or reuse while a
wait is pending. A private mapping inherited by fork is also not a shared word.

## Design gates before an API

1. Define the supported participant model and how a word reaches each
   participant. For the existing process-based parallel runtime, that means an
   explicitly shared mapping created before fork and a scoped worker/join
   contract, or another separately designed sharing mechanism. Do not assume
   the deterministic `par_for` contract permits arbitrary shared side effects.
2. Specify an opaque capability with a stable address, at least four-byte
   alignment, exactly initialized 32-bit storage, atomic-only access, and no
   exposed writable byte aliases. Define atomic memory order and compiler
   ordering, including visibility across supported processes.
3. Specify a race-free lifetime: each participant's capability remains valid
   throughout every load/store/wait/wake; destruction or address reuse is
   impossible until every participant and pending operation has finished.
   Failure and process-exit paths must be included. Choose and verify a scoped
   join or another explicit ownership protocol rather than assuming a linear
   owner covers aliases in other processes.
4. Extend source checking and mandatory SIR verification together: nominal
   capability provenance (including raw SIR rejection of forged values),
   ownership and participant lifetime across calls and control flow, atomic
   memory/effect summaries and optimizer barriers, and target restrictions.
   The raw `std.sched` process/address operations also require an explicit
   confinement rule covering transitively called code and forged SIR. The
   fail-closed preflight now rejects every intrinsic outside the argued
   allowlist (the execute entry, participant borrows inside an
   execute-bound worker, boolean `Assert`), all parallel and async
   constructs, and any owner type in metadata, anywhere in a candidate
   program containing the reserved type; see "Verified execute form" below
   for the allowlist argument. This gate is not a participant/lifetime
   proof. Host code must use the correct
   cross-process futex operation rather than
   `FUTEX_PRIVATE_FLAG` when the word is shared between processes.
5. Define wait results including changed value/EAGAIN, EINTR, spurious wakeups,
   timeout and errors, and require callers to recheck the atomic predicate.
   Specify whether timeouts are supported and whether any operation retries.
   Wake count and integer ranges must be checked before entering the kernel.

## Evidence required to open the gates

The following are independent obligations. Passing the current syntactic
candidate check, native fixtures, or even a full regression suite discharges
none of them by itself:

| Obligation | What a future implementation must establish |
| --- | --- |
| Word provenance and representation | Every participant derives from the same live, aligned, initialized shared 32-bit allocation; arbitrary integers, forged SIR, stale owners and writable byte aliases cannot become participants. |
| Participant confinement | The whole transitive program prevents escape through return values, aggregates, calls, async/parallel work, untracked forks, raw addresses and unreachable or optimizer-created paths. A function-name check alone is insufficient. |
| Exact lifetime and cleanup | Every created participant and outstanding operation ends before unmap or reuse on all normal and failure paths. The process model rules out competing reapers, changed SIGCHLD policy and stale/reused PID identity throughout the scope, not just at startup. |
| Callback safety and progress policy | Worker arithmetic, stack, control flow and callback ABI are verified under the actual target; abnormal exit while another worker waits must not be described as recoverable or guaranteed to terminate. |
| Compiler and target preservation | The verifier checks the actual transformed snapshot; effects, worker symbol binding, atomic ordering and cleanup survive every enabled O0–O3 transformation and cache path on each supported target. Backend/native tests supplement, not replace, that argument. |

Changes that weaken a fail-closed gate must name the obligation they discharge,
cover forged and unreachable SIR as well as source code, and explain why other
obligations remain closed. In particular, a real child join or successful
`munmap` does not establish that no untracked participant retained the word.

## Verified execute form (opened gate)

The mandatory verifier now admits exactly one scoped shape: the
complete-scope execute form. A program qualifies only when all of the
following hold on the exact snapshot being verified:

* Every `ScopedExecute { worker }` site passes the site checks (arity,
  literal or entry-initialized integer operands) and binds by name, in this
  snapshot, to exactly one function with the signature
  `(participant: ScopedFutexParticipant, index: int) -> int` that satisfies
  the worker subset: scalar locals only, no rebinding of the participant,
  direct participant borrow as the first argument of every atomic
  operation, whitelisted arithmetic (no divide, remainder or shifts),
  lexically scoped loop control and an explicit final return.
* Atomic `ScopedWordLoad/Store/Cas/Wait/Wake` appear only inside a worker
  that some execute site binds — a participant parameter alone never
  authorizes atomic access, and a bound worker's operations are rejected
  while any function carries an ordinary call edge into it.
* `Assert` on boolean operands is the sole other admitted intrinsic.
  `ScopedRun`, `ScopedWordCreate/Drop`, every scheduling, memory, printing
  and host intrinsic, parallel and async constructs remain rejected with
  E0901 everywhere, including unreachable code and functions. Reserved
  owner types are rejected outright by the candidate nested-capability
  checks; participant metadata is confined to direct worker parameters.
* The whole-program confinement receipt runs twice independently: from
  layout preflight whenever reserved metadata exists, and from the
  structural walk at the first scoped operation (operation-only SIR has no
  reserved type in metadata and must not bypass it). Final verification
  after any transformation repeats both.
* The participant is excluded from exit-time linear accounting because it
  has no consuming operation by design (`ScopedWordDrop` admits only the
  owner). Confinement — direct borrow, no rebinding, no escape, binding to
  a live scope entry — replaces that discipline for this form.

Obligations discharged by this gate, per the table above:

* **Compiler and target preservation** — verification runs on the actual
  snapshot after every `optimize_program_with_tier` call; a program that
  passes verification but trips the independent scoped fence is preserved
  by identity at every tier (no transformation, cache insert, inlining or
  string/symbol rewrite touches it), and final verification repeats the
  name, signature and confinement checks on that snapshot. Cross-target
  emit remains E0902 on every other backend.
* **Participant confinement** (syntactic half) — the whole-program
  traversal covers unreachable branches and uninvoked functions; escape
  through return values, aggregates, ordinary calls, async/parallel
  constructs, rebinding or unbound participants is rejected.

Deliberately not discharged at v1 (both since opened by futex v3, see
"Source-level API" below):

* The source-level API: at v1 `StdFn::resolve` did not spell these
  intrinsics, the reserved types were not source-resolvable, and no
  source syntax existed. Opening a gate does not create a public API —
  the API arrived later, with its own evidence.

Evidence: `tests/futex_v1_verify.rs` (structural verification, target
restriction, tier identity preservation, native concurrent run of the
emitted binary at O0–O3, and the negative cases above) and the
`scoped_word_lowering_tests` module in `src/codegen_x86_64.rs` (private
lowering, join fault injection and owner-form runtime behavior).

## Bounded owner form (opened gate)

The second gate admits the owner lifecycle — create a shared word, run any
number of participant waves against it, consume it — as a statement-level
form. A program qualifies only when all of the following hold on the exact
snapshot being verified:

* `ScopedWordCreate` appears only as the init of a `let`/`assign` whose
  target is a direct `ScopedFutexWord` local (one qword, never a parameter,
  return, struct field or aggregate element — the candidate
  nested-capability checks enforce the shape). Its initial word is a
  u32-bounded literal or an entry-initialized integer local, and its status
  operand is a direct mutable full-width-int slice local defined somewhere
  in the function by `SliceFromArray(frame_array, literal_extent)` over a
  frame array of full-width ints whose extent matches that storage. No raw
  address, caller-provided parameter slice or foreign buffer can appear in
  the status role.
* `ScopedWordDrop` appears only as a discarded statement expression
  consuming that direct owner local with the same status rule. Its result
  carries no capability: on a failed unmap the unchanged owner value is
  discarded and can never be used again — a failed unmap may leak a page
  but cannot produce a use-after-free.
* `ScopedRun { worker }` is site-checked against a direct owner local, a
  count of 0..=64 as a literal or initialized integer local, and a worker
  bound by name to the `(participant, int) -> int` signature in this
  snapshot. Execute sites bind workers the same way; word operations are
  admitted only inside a worker that some execute **or run** site binds.
* The whole-program confinement receipt runs for all five operation
  classes, the dedicated SIR type pass re-checks the status slice, and the
  mandatory definite-initialization/resource-lifetime dataflow over the
  same snapshot establishes the linear discipline independently: the owner
  is defined exactly once over a dead slot (no overwrite of a live owner),
  consumed exactly once by the drop (no double consume), never read before
  acquisition or after the move/free, and never live at an exit. Position
  and definite initialization of the status slice are that dataflow's
  result, not this receipt's claim.
* The independent optimizer fence still rejects any program carrying the
  reserved type, so every admitted owner-form program is preserved by
  identity at O0–O3 — no transformation, cache insert, inlining or
  string/symbol rewrite may touch the snapshot. Cross-target emit remains
  E0902.

Obligations discharged by this gate, per the table above:

* **Word provenance and representation** (syntactic half) — the only value
  that reaches an owner local comes from `ScopedWordCreate` (type checking
  rejects any other initializer), the word itself comes from the runtime
  helper's `MAP_SHARED` anonymous page with the initial word written
  before publication, and no writable byte alias or forged integer can
  become an owner or a status buffer in admitted SIR. The runtime helper
  validates initial range, status pointer alignment and length and fails
  closed with a published errno.
* **Exact lifetime and cleanup** (syntactic half) — create-once,
  consume-once, no-use-after-drop and no-live-owner-at-exit hold as dataflow
  facts on every path including branches and loops; at runtime the run site
  performs an exact join of every spawned participant and **terminates the
  process (exit 103)** rather than return with an unresolved participant,
  and the drop site munmaps only a validated page-aligned owner. Failure
  paths publish errno and never publish a partially initialized word.

Deliberately not discharged, still closed:

* **Reaper assumptions** (PID reuse, competing reapers, changed SIGCHLD
  policy across the scope) and the exact **callback progress policy**
  (abnormal exit while another worker waits) remain runtime-side evidence
  only: the join table is private and exact, but this gate proves no
  kernel-level property about other reapers or signal dispositions.
* **Quiescence for the pidfd alternative** and the source-level API remain
  closed as above.

Evidence: `tests/futex_v2_verify.rs` (admission, target restriction, tier
identity preservation, native run at O0–O3, and the negative cases: forged
initializers, non-statement create/drop, foreign status buffers, parameter,
return and nested owner metadata, use before create, double drop, use after
drop, live owner at exit), the `scoped_word_lowering_tests` module in
`src/codegen_x86_64.rs` (private owner-form runtime behavior, join fault
injection), and the mandatory `sir_init`/`sir_lifetime` passes that carry
the linear facts asserted above.

## Source-level API (opened gate)

The source spelling reserved at v1 exists as of futex v3. Two type
names are ordinary source types: `FutexWord` (the linear owner, created
and consumed exactly once) and `FutexParticipant` (the borrow token a
worker receives as its first parameter; source never creates, moves or
destroys it). `StdFn::resolve` spells nine operations under `std.os`:

* `futex_create(initial, &mut status) -> FutexWord` — binds the bounded
  owner; `initial` is a u32-range integer and `status` a direct mutable
  slice of a frame `[int; N]` array (the parser materialises a
  non-local slice operand into the direct slice local the site check
  requires, defined by `SliceFromArray(frame_array, literal_extent)`).
* `futex_drop(word, &mut status)` — consumes the owner exactly once;
  the source linear checker rejects reuse and scope exit without a
  drop.
* `futex_run(worker, word, count)` / `futex_execute(worker, initial,
  count)` — the leading worker argument is a function NAME (the
  language has no function values): the parser binds it to the
  variant's symbol field, and the mandatory verifier re-checks the
  bound worker's name, signature and confinement on the final
  snapshot. Generic or unknown workers are rejected at the call site
  (E0113/E0012).
* `futex_load(participant)`, `futex_store(participant, value)`,
  `futex_cas(participant, expected, desired)`,
  `futex_wait(participant, expected)` and
  `futex_wake(participant, count)` — valid only inside the bound worker
  on its `FutexParticipant` parameter; a participant operand in the
  parent fails with E0901, and non-participant operands fail with
  E0113.

The source layer adds syntax shaping and precise diagnostics only; every
safety property remains the mandatory SIR verifier's fail-closed
judgement on the final snapshot, and every positive path runs the same
verify → emit → native pipeline as the SIR fixtures. Non-Linux targets
reject the source form with E0902. The futex word itself lives in the
runtime's `MAP_SHARED` page and is worker-visible only — the `status`
slice carries bounded errno receipts (0 after a successful create and a
successful drop) — while the complete-scope execute form returns the
final word value on a clean join.

Evidence: `tests/futex_v3_source_api.rs` (owner, execute and cas-loop
programs at O0–O3 native, six rejected source programs with pinned
diagnostics, non-Linux target rejection).

## Callback progress policy (observed)

The public evidence must state what a bound worker's abnormal behaviour
does to its caller. The following is the observed behaviour of the
emitted runtime, each case pinned by a native test:

* A worker that exits with a nonzero status fails the join: `run`
  returns a nonzero failure status of its own — not the worker's exit
  code — and never a clean result. The caller must treat the scope as
  failed and still consume the owner with `futex_drop`; no parent-side
  read of the word exists by construction, so there is no word state to
  reuse.
* A worker killed by a fatal signal (SIGKILL, SIGSEGV) is reaped with a
  signal status: the join fails visibly the same way. Because the
  worker is dead, no participant can remain live, so the process does
  not fail-stop.
* A stopped (SIGSTOP) worker never reaches a terminal state. With the
  ordinary scoped `wait4(pid, ..., 0)` and no traced-child stop reporting,
  the join blocks indefinitely — no internal timeout and no premature
  return. If a tracer makes a stop status visible, that status is still
  nonterminal: it must be classified as lost, never as a successful join,
  and the worker must still be cleaned up. This is the no-cancellation
  boundary of the current design: a hung worker hangs the scope, and an
  external kill of a hung worker unblocks the join with the visible failure
  above.
* When a join returns while a recorded PID is still unresolved (wait
  failure paths), the emitted scan fail-stops the process with exit 103
  rather than return to code that could destroy or reuse a possibly
  live owner.

Evidence: `tests/futex_v3_progress_policy.rs` (nonzero return, hang +
external SIGKILL, external SIGSEGV, SIGSTOP blocking — native O0
binaries reaped through bounded `try_wait` deadlines).

## Candidate implementation boundary: structured process scope

A minimal useful extension could introduce a **new** effectful structured
process scope, separate from `par_for`: create a fixed number of words before
starting workers, make scoped capabilities available to the parent and those
workers, then join all successfully created workers before allowing the scope
to return or its mappings to be unmapped. The syntax has since
materialised as function workers named at the call site
(`std.os.futex_run(worker, word, count)`, see "Source-level API" above);
this document still does not provide block-worker syntax. Workers must not be permitted to retain a
capability outside the scope, send it through an untracked channel or create
additional untracked children with it. A successful join alone does not make
an unsound escaping capability safe.

The parent must record every **successful exact child PID**. A fork failure
must not be counted as a child; after a partial start, every recorded child
must still be handled. Join must use the recorded PIDs, retry `wait4` on EINTR,
handle non-EINTR failure without treating the child as joined, and not mistake
an unrelated child's exit for the completion of a scoped worker. PID identity also depends on the child remaining waitable:
SIGCHLD disposition inherited across exec (including `SIG_IGN` and
`SA_NOCLDWAIT`), competing child reapers, and PID reuse require an explicit
policy. The first implementation must reject unsupported dispositions and
untracked reapers or use another independently verified identity protocol;
`wait4` on a bare stale PID is not sufficient evidence. Failure,
abort, control-flow exits, early return, and nested scopes need explicit cleanup
semantics. A worker blocked indefinitely in a wait can make join block forever;
the API must not claim cancellation or progress. Worker termination and errors
need a documented policy rather than silently implying successful work.

The legacy public `__rt_sched_wait` helper calls `wait4(-1, ...)` and remains
only as permanent `StdFn::SchedWait` compatibility. The compiler’s
`par_reduce` and `par_for` worker/join lowering does not use it for its joins:
they record successful child PIDs and join those exact PIDs with
`__rt_scope_wait_exact`, retrying EINTR and treating stopped/nonterminal
results as lost chunks. Explicit source calls to `std.sched.wait`, including
in cached parallel bounds, retain their public behavior. Thus the any-child
helper is not a join primitive for scoped workers, and a new scoped
implementation must not rely on it. Changing the existing scheduler itself
would require separate regression and compatibility work.

The shared mapping must use an actual `MAP_SHARED` anonymous allocation before
fork; the page-aligned mapping provides the initial alignment, but the compiler
must still prevent capability forgery and non-atomic aliases. Use the shared
futex operations, not the private flag. A possible first subset is 32-bit
sequentially consistent load/store/exchange/CAS and wait/wake with validated
`u32` values, no raw pointer, no exported mapping, and no timeout initially.
`wait` must return EINTR and EAGAIN, allow spurious returns, and never be
presented as a predicate check by itself. These choices remain a proposal until
source and SIR contracts, lowering, failure handling and real concurrent tests
are implemented together.

## Experimental clone-time pidfd alternative

The PID-reuse and competing-reaper obligations motivate a separate Linux
x86-64 experiment whose primitives are now composed into an internal (still
non-public) execution path, described below. `__rt_scope_clone_pidfd_registered`
uses the legacy x86-64 `clone(CLONE_PIDFD | SIGCHLD, NULL, &pidfd, NULL,
NULL)` ABI to obtain a pidfd atomically with child creation, rather than
calling `pidfd_open` after fork. A later `pidfd_open(pid)` alone is not an
identity proof: another reaper can consume the original child before that
lookup and the integer PID can be recycled. The clone helper records the PID
before publishing the fd. An injected positive clone result with an unwritten
fd or impossible PID is unresolved, not a successful start; the PID slot and
any nonnegative fd are retained rather than silently losing known resources.

`__rt_scope_wait_pidfd_exact` uses `waitid(P_PIDFD, fd, ..., WEXITED, NULL)`
with a private `siginfo` record. It retries EINTR, initializes all inspected
fields to non-success sentinels on every attempt, and accepts only an exact
PID, SIGCHLD, CLD_EXITED and exit code zero. A competing reaper yields an
error such as ECHILD, never a successful join. In particular, an abnormal
exit or mismatch may already have been consumed by `waitid`; returning an
error is deliberately ambiguous and must not be interpreted as a retryable
live child or as permission to free an owner. An experimental
`__rt_scope_wait_pidfd_all` scans at most 64 exclusive (PID, fd) pairs,
continues after errors, records the first error, and clears only a PID for an
exact normal successful join; every fd remains the caller's responsibility.
A retained pair after error is an unknown lifecycle, not proof that retry,
close/reuse, or owner destruction is safe. The table helper relies on unique
matching pairs and exclusive fd ownership; it cannot establish these
properties or handle arbitrary malicious aliases. The three primitives above
neither close descriptors nor implement the table, startup gate, callback,
cleanup or public API on their own.

### Experimental pidfd composition (internal, not a public contract)

Four further emitted helpers compose the primitives into a complete private
execution path that mirrors the registered-fork composition:
`__rt_scope_start_workers_pidfd` (validate every pair is pristine, install
the SIGCHLD-safe disposition, arm the private gate, clone each worker with
`CLONE_PIDFD | SIGCHLD`, publish the RUN gate), `__rt_scope_wait_pidfd_all`,
`__rt_scope_close_pidfds`, and `__rt_scope_execute_private_pidfd`
(`word_new`, table initialization, run, residue scan, result read,
`word_free`). This composition is reachable only from the internal emitted
`ScopedExecute` lowering; the source-level execute intrinsic still requires
its external proof, and nothing here opens a public API.

Descriptor cleanup is strict and two-pass: `close_pidfds` validates the
whole table (every PID zero, every fd either -1 or a nonnegative in-range
descriptor) before the first `close` syscall, so a forged or out-of-range
record prevents any partial cleanup. Each descriptor is closed exactly once;
a slot becomes -1 only when `close` returns exactly zero. On any close error
the first error is returned, the slot is retained, and later pairs are not
processed — the retained pair is unknown state, never a retry or reuse
permission. Count zero is a no-op success; a null or misaligned table is
-EINVAL.

`start_workers_pidfd` validates all pairs pristine before the first clone
and returns -errno on clone failure while retaining every successfully
recorded pair. `run_joined_pidfd` therefore still joins and closes those
recorded pairs after a start error before returning the start error, so a
partial start never leaks children or descriptors; a wait error returns
without closing (the affected pairs are unknown), and a close error is
returned as-is. After `run_joined_pidfd` returns, the execute composition
scans the whole table: any residue (a nonzero PID or a live fd) means an
unknown lifecycle or failed cleanup and the process fail-stops with
`exit_group(103)`; a failure to release the shared word fail-stops with
`exit_group(104)`. This is deliberately stricter than the registered-fork
composition, which returns -EIO: a pidfd pair that survived the run cannot
be proven joined or closed, so the composition never publishes a result and
never returns to the caller. Only an all-pristine scan publishes the word
value and returns success.

| Observation | PID slot | fd slot | What it establishes |
| --- | --- | --- | --- |
| Never started | zero | initially -1 | No registered child, assuming exclusive initialization. |
| Clone succeeds | exact positive PID | nonnegative fd | A handle was returned with the child; the caller must protect and track it. |
| Exact normal join succeeds | zero | unchanged | This child was reaped with exit status zero; the fd remains open and owned. |
| Wait fails, reports an abnormal status, or reports mismatched fields | unchanged | unchanged | Unknown lifecycle; a wait event may already have been consumed. |
| Clone reports positive PID with invalid/unwritten fd | positive PID retained | -1 | Unresolved child identity; do not pretend no child exists or release shared state. |
| Close returns exactly zero | unchanged | -1 | This descriptor was closed once by this helper; no other claim remains. |
| Close fails or validation rejects a record | unchanged | unchanged | No descriptor was closed in that pass; retained state is unknown, not a cleanup permit. |
| Run returns with any nonzero pair | unchanged | unchanged | Execute fail-stops with exit code 103 before publishing any result. |

In particular, `PID == 0` does not mean the fd is closed; it can be fd 0.
The pair array cannot represent every failure distinctly, prove that its
contents have not been forged, or tell a live child from a consumed abnormal
exit. `wait_pidfd_all` can itself block forever on a later participant
even after an earlier error; it is not a cancellation or progress mechanism.
The composition inherits that property.


Clone-time pidfd support and `waitid(P_PIDFD)` require suitable Linux kernel
versions and may be denied by seccomp or other policy. There is currently no
fallback or negotiated public feature gate. Safe use still requires proving
exclusive, live pidfd ownership (including that no unrelated code closes and
reuses the descriptor), exact registration, stable SIGCHLD semantics,
participant confinement, callback ABI, full cleanup, and progress policy.
A tracer can fabricate an entire valid record or descriptor; the sentinel
checks do not make a hostile syscall interceptor trustworthy. Native fixtures
exercise real clone-time pidfd creation, close-on-exec, the absence of the
new pidfd from the child's unshared descriptor table, exact wait, abnormal
exit and an already-reaped child. The table observation is for this clone flag
combination and does not confine any descriptors inherited before cloning.
In particular, a later worker inherits earlier workers' pidfds from the parent
(the fixture verifies this on a real kernel), even though it does not inherit
its own newly created pidfd. `FD_CLOEXEC` does not prevent use before exec.
Any future confinement argument must account for these inherited references;
bounded ptrace fixtures test unwritten and
partially written synthetic results, EINTR reset, and incorrect fields. These
are evidence for these private helpers only, not a proof of a complete scope.
Recognized missing kernel or sandbox support is reported as a test skip, not a
passing runtime result.

## Internal building blocks, not a public contract

`src/host_runtime_x86.rs` can emit a SIGCHLD-disposition preflight,
registered-fork and exact-PID wait4 helpers, a fixed-worker start helper, a
bounded wait-all helper, and shared-word allocation, load, store,
compare-exchange, futex wait/wake and unmap helpers. Registered fork assumes a
private, exclusive writable PID slot; wait-all clears only successfully reaped
terminal children, keeps failed or stopped entries, retries EINTR and continues
after errors. A ptrace-stop is not proof of termination. The
SIGCHLD check accepts only default disposition without `SA_NOCLDWAIT`; it is a
snapshot, not protection against later changes or another reaper.
`__rt_scope_start_workers` validates the whole private PID table and the
current SIGCHLD disposition before starting, records each successful fork,
and leaves prior entries intact on a later fork
failure. A private gate in the owner page holds children before callback entry
until all forks succeed; on partial failure they exit without running callbacks.
The gate occupies offset 4 and must never be accessible to callback code; a
new group must not start until all earlier users of that gate have joined. The
startup wait uses shared futex operations with a relative 10 ms timeout; after
wake, interruption or timeout, workers compare their actual parent PID to the
starter and exit if reparented. Timeout bounds the delay after a lost or failed
wake, provided the child is scheduled and the wait syscall works. This limits
orphaned waiting at that startup point but is not general crash recovery.
Unexpected wait or parent-query failure is reported as abnormal worker exit.
After release each
child calls a supplied private SysV worker entry and terminates; nonzero worker
results become abnormal exit status. Once callbacks start, a worker may wait
forever and join does not cancel it. The helper assumes a compiler-verified
worker that cannot escape, access the gate or create untracked children.
`__rt_scope_run_joined` additionally composes start and exact join: it reports
start failure only after successful cleanup, reports a join error preferentially
if cleanup fails, and preserves unresolved PIDs in the caller-owned table. It
never frees the word; the caller must retain both word and unresolved PIDs.
An additional experimental `__rt_scope_execute_private` composes mapping,
fixed-group start, exact join, value read, and unmap entirely within one runtime
call. It never returns the mapping or PID table; it publishes the final value to
an exclusive output slot only after successful cleanup. Completed failures
return a negative status without modifying the output. An unresolved PID
terminates the process with status 103; unmap failure terminates it with 104.
The private allocators also treat a successful mmap at address zero specially:
zero is reserved as an owner sentinel, so they unmap it before returning
`-ENOMEM`. If that cleanup reports any nonzero result they fail-stop with 104
instead of silently losing an unrepresentable live mapping. A synthetic ptrace
fixture exercises these branches by skipping both syscalls; it does not prove
that a real zero-address mapping or cleanup occurred.
This fail-stop behavior is private experimentation, not an agreed public API
or crash recovery. The helper still assumes a proven confined callback, valid
disjoint output, and no untracked processes, reapers, or SIGCHLD changes. It
does not provide those proofs. For review, its intended private state changes
are:

| Stage | Success | Failure or unresolved state |
| --- | --- | --- |
| Allocate | A live shared owner exists, but is not exposed. | Negative error returns with output unchanged. A zero-address mapping must first be unmapped; uncertain cleanup fail-stops. |
| Start | Every successful fork has a recorded exact PID before the next fork; only a completed group opens the callback gate. | A partial start opens the abort gate; recorded children still require exact joins. A pre-start failure creates no participant. |
| Join | Each exact, terminal child is reaped and its PID slot cleared. | EINTR retries; a failed, mismatched or nonterminal result retains the slot. The helper fails closed if any slot remains unresolved, even when another error is already known. |
| Release and publish | After all slots are clear, unmap succeeds; only then may a successful result be written. | Unmap failure fail-stops; a completed worker/start error returns only after successful unmap and never publishes output. |

These transitions depend on the external confinement and exclusivity
assumptions above. In particular, a cleared PID table does not prove that an
untracked child lacks the mapping, and neither the timeout nor fail-stop is a
cancellation protocol.

An experimental internal `ScopedExecute` SIR
variant calls this helper with initial value and participant count and returns a
u32 value or negative errno, without passing an owner or output pointer in SIR.
Its worker is named by a string-table symbol; only test-only emission can reach
it. Mandatory SIR verification rejects it even without reserved type metadata,
including unreachable code and O0–O3, and it is absent from source resolution.
A separate bounded optimizer fence rejects reserved scope metadata, including
nested types and unused struct fields, and reserved scope operations, including
operation-only malformed SIR and unreachable nested expressions, before any
optimizer tier runs. Exhausting its scan or type-depth budget also rejects; it
is not a verifier or proof of optimization preservation. Effect analysis treats
create, run, and complete-scope operations as possibly allocating, and
propagates this conservatively to callers; the shared-word operations are also
memory-effect barriers. Native fixtures
exercise a one-word CAS/futex mutex across four processes (800 total
increments), invalid inputs and unrelated children. Injected mmap, each fork,
repeated wait4 EINTR, combined fork/wait4 and munmap failures test cleanup and
fail-stop paths. A synthetic `rt_sigaction` error or impossible positive result
is rejected before any fork, followed by real unmap without publishing output;
the positive-result test skips the syscall and leaves its output unwritten.
The SIGCHLD query initializes both inspected fields to unsafe sentinels before
calling the kernel. Synthetic successful returns that leave both fields, only
handler, or only flags unwritten are rejected before any fork; this does not
detect a fully forged safe record or prove that disposition stays unchanged.
Additional synthetic exact-wait returns cover zero, an unexpected
PID and stopped/continued statuses: none may clear the PID or release the owner,
and a subsequent real wait must reap the same child. The wait helpers reset a
nonterminal sentinel in their private status slot before every wait4 attempt:
a substituted exact PID without a status write is rejected rather than clearing
the slot. A synthetic EINTR that first writes a fake success status also checks
that the next retry resets the sentinel. These tests skip the affected kernel
calls; a tracer or interceptor that forges *both* PID and terminal status can
still deceive this protocol, and this does not prove exclusive child ownership.
A pipe holds that child alive until the first join has returned and both retained values are checked;
no sleep-based timing assumption is needed. The native invalid-status test
likewise holds a real participant until its checks finish. The trace also observes
that the private result slot has not
been published immediately before cleanup or at fail-stop; it does not substitute
for compiler proof or actual syscall side effects.
Neither raw callback addresses nor the PID table are exposed through source or SIR.
They are deliberately absent from the source intrinsic catalog. An internal
`ScopedRun { worker }` variant records an index into the program string table
naming a worker, not a source address or function-vector index. Its experimental
x86 lowering resolves that symbol against the final function vector and uses a
relative relocation, allocates and zeroes a private 64-entry PID table, and calls
`run_joined`. Function-vector reordering therefore does not retarget the call.
If a PID remains unresolved after the call, lowering exits the parent process
with status 103 rather than return to code that could destroy the word. This
fail-stop is not a public error contract or a substitute for preventing
competing reapers, proving worker confinement, or handling process failure.
The symbol still depends on the string table and unique names, and existing
reachability does not treat it as a call edge. As a conservative interim guard,
the whole-program TCO/ICF/inlining/dead-function pass now skips any program
with a direct reserved owner or participant in function metadata; it therefore
cannot prune or merge a candidate worker in that pass. This guard is not a
verifier, does not detect every malformed raw-SIR representation, and does not
cover other optimization phases or prove stable string-table contents. The per-function optimizer and its cache also bypass any function with direct
reserved owner or participant metadata; such functions are neither transformed
nor read from or inserted into that cache. This does not guard earlier or later
program-wide phases, malformed metadata, or unrelated functions. For the
verified execute form these preservation properties now hold by identity: a
program that passes mandatory verification but trips the independent scoped
fence is bypassed by every optimizer tier — no transformation, cache insert
or string/symbol rewrite touches the snapshot — and final verification
repeats the name, signature and confinement checks on that preserved
snapshot (see "Verified execute form"). The owner form remains outside the
gate.
Internal `ScopedWordCreate/Drop/Load/Store/Cas/Wait/Wake` SIR variants have nominal
operand and x86-64 emitter contracts, but the mandatory verifier rejects the reserved
owner type, and the confinement gate rejects all intrinsics in programs
containing it. Outside such programs `ScopedRun`, `ScopedWordCreate` and
`ScopedWordDrop` are still rejected unconditionally by structural
verification, while `Load/Store/Cas/Wait/Wake` are admitted only as direct
participant borrows inside an execute-bound worker (see "Verified execute
form"). Thus no verified Golda program can emit the owner form, and no
verified program can hold a bare owner pointer in SIR. The word operations
take an internal pointer argument that requires an already proved live
allocation and correct lifecycle; alignment/null checks alone do not provide
provenance for it. Their existence must
not be mistaken for a safe API. The internal checked create/drop helpers use
an exclusive, disjoint mutable status slot: create publishes a pointer only
on successful mapping, and drop returns the original owner if unmapping fails.
A separate private `__rt_scope_join_and_drop` composes exact join with checked
unmap: it retains the owner on any join or unmap error, including abnormal
worker exit, and may release only after a subsequent successful join. It
assumes an exclusive accurate private PID table, an exclusive private writable
status slot disjoint from the mapping and PID table, no untracked participants,
no competing reapers and no PID reuse. These
conventions do not themselves prove status provenance or participant quiescence.

Reserved `Type::ScopedFutexWord` (owner) and
`Type::ScopedFutexParticipant` (worker-side token) exist only in Rust-side
compiler metadata. They are nominally distinct: word access contracts admit
either token but the consuming drop contract admits only the owner. Both are
conservatively linear for now. Mandatory SIR layout preflight rejects either
type, including nested occurrences; there is no source syntax, participant
constructor, or proof that a participant was created by a live scope. These
fail-closed reservations are not an implementation of ownership, borrowing,
or scoped participant verification. A bounded, deliberately narrow worker
preflight now checks a candidate participant parameter may occur only as the
direct first operand of the five word-access operations; it rejects user calls,
other intrinsics, aggregate locals, async and parallel constructs. Its scalar
read subset permits ABI parameters and locals initialized by an unconditional
literal-only entry prefix; writes later in a branch or loop do not establish a
readable fact. Worker expressions also reject division, safe division,
remainder and shifts syntactically, even with apparently safe or forged
intervals and in unreachable branches. This avoids relying on unproven
cross-tier division/shift behavior; it does not prove overflow, typing, loop
termination, or the arithmetic semantics of the remaining operators. These
rules are not general control-flow or participant-provenance validation.
Ordinary SIR calls to a candidate worker
are also rejected, including in unreachable code.
A separate bounded run-site preflight checks the string-table symbol, unique worker
name, candidate signature/body, a direct nominal owner local, and a bounded
literal or entry-initialized integer-local worker count. It does not prove that
the owner local is initialized, exclusive, live, or genuinely created by the
allocator; its dynamic count is still checked by the runtime. A corresponding `ScopedExecute` site preflight requires literal operands or
direct integer locals initialized as ABI parameters or in a literal-only
entry prefix, plus the same uniquely named confined worker. It checks even
unreachable sites; conditional, loop-only and later assignments do not grant
entry facts. The runtime checks numeric ranges. This operand subset does not
validate all other scalar reads or control flow in the caller. A separate bounded
whole-program candidate preflight builds a body-derived reverse call graph and
rejects `pure` metadata on workers, scope executors and transitive callers,
including through unreachable calls and cycles; unknown or ambiguous callees
reject. This is not a general effect proof or optimizer-preservation proof. The
preflight also rejects ordinary calls to workers, other intrinsics and
parallel/async constructs even in unreachable functions, and checks nested
type metadata for hidden owner/participant types.
The whole-program preflight charges each function and parameter against one
global traversal budget, including empty functions, before scanning their
metadata; exhausting that budget rejects the candidate. The mandatory
participant preflight runs this extra check, but its result is deliberately
not a proof receipt and cannot open either gate: the original
strict whole-program gate and unconditional type rejection still follow it.
This is only a necessary syntactic condition: it does not establish participant
provenance, a valid structured entry, scope lifetime, initialization, arithmetic safety,
cleanup, or target correctness. The existing whole-program gate still rejects
all intrinsics and the reserved types remain unconditionally rejected.

The worker syntax preflight also rejects `break` or `continue` outside a
lexically enclosing loop, even in unreachable branches, and requires an
explicit value-return as the last top-level statement. The latter is a
conservative shape check: it can reject branches that both return and does not
prove termination, numeric safety, ABI correctness or cleanup. It does not
open the mandatory verifier or optimizer gates. The skipped-wake fixture no
longer uses a scheduling sleep; its narrower evidence remains as stated below.

The native tests in `tests/support/linux_scope_*_native.py` run the emitted
x86-64 machine code in separate test processes. They exercise a shared mapping
across fork, a real blocked wait/wake, a real interrupted wait, atomic values,
exact-child wait, an unrelated child, interrupted wait4, and real SIGCHLD
settings. The unrelated child is observed as exited via `waitid(..., WNOWAIT)`
before the exact join, so the test does not depend on a sleep or accidentally
consume its status. Injected failures check fork registration, checked allocation and
unmap failure ownership, and the futex opcode, arguments and EINTR policy;
they are not real syscall side effects. The owner-failure fixture also retries
a real unmap after the injected failure. Separate native fixtures combine
registered workers, shared atomic operations and exact joins, including a
four-process mutex whose test-only machine-code callback calls the futex word
helpers. The separate lifecycle fixture coordinates worker readiness with a
bounded blocking pipe read after real shared CAS operations, not sleep-polling.
Other fixtures check startup fork failures, completion with the startup wake
skipped, reparenting, and retention on invalid PID and abnormal child exit. The
skipped-wake fixture does not establish that a child was already sleeping when
the wake was skipped; it is not proof of timed-wait recovery. The parent-death fixture
uses an exact blocking wait with an alarm-bound failure path rather than
sleep-polling; it tests only the startup gate, not general crash recovery. A private,
test-only x86-64 emitter fixture bypasses the verifier to exercise word-call
register marshalling and confirms public emission rejects the forged program.
A second private emitter fixture reorders the function vector, runs the
symbolically relocated worker with four children, checks their distinct indices
through a shared CAS-updated bitmask, checks empty and invalid group sizes, and injects a wait4 error to check the
unresolved-PID fail-stop path. It also injects fork failure at each of four
positions and checks that callbacks do not run, earlier workers are joined,
and the owner can be dropped. Combined partial-start and join failures are
also injected to check the fail-stop path. A nested expression exercises stack
alignment and restoration. Both normal and diagnostic lowering are tested.
None of these tests exercise a verified Golda futex program, O0–O3 scoped
optimization, participant escape, cleanup paths, or scoped joins. The existing `par_for` scheduler has
not been changed to use the internal exact-PID helper.

Acceptance needs native Linux x86-64 tests with actual concurrently running
participants, contention and teardown, O0–O3 ordering, negative source and
forged-SIR lifetime/provenance tests, target rejection, and syscall/failure
coverage. Fault injection alone cannot demonstrate concurrent kernel behavior.
Futex2 and other target ABIs remain outside this design.
