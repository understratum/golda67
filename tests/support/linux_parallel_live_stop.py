"""Stop a real parallel worker during payload publication.

This is deliberately not a synthetic wait-status injector.  The tracer follows
fork events, places a breakpoint at the emitted payload-publication call, and
replaces that instruction in the child's private copy with a tiny stub which
calls ptrace(PTRACE_TRACEME), getpid, and kill(self, SIGSTOP).  The child is then
detached from this tracer.  Its actual parent (the emitted program) consequently
observes the kernel's stopped wait status through its ordinary exact wait4.

The payload and valid-marker qwords are both checked before and after that
status.  They must still be zero: the test therefore distinguishes serial
recovery from incorrectly combining an unpublished payload.  A stopped event is
not a terminal join.  The known stopped child is resumed and killed through its
pidfd, and this subreaper performs its one terminal reap after the emitted
program exits.  Every other worker must be terminally reaped by the emitted
program's exact-PID join.

Usage: linux_parallel_live_stop.py live_stopped EXECUTABLE [REPORT]
"""
import ctypes
import json
import os
import signal
import sys


class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]


libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long
MASK64 = (1 << 64) - 1
MARKER = bytes([0x48, 0xC7, 0x07, 0x01, 0, 0, 0])
# __rt_sched_store: mov qword ptr [rdi], rax; ret
STORE_HELPER = bytes([0x48, 0x89, 0x07, 0xC3])
# This stub was checked against the kernel, not against a fabricated status.
# ptrace(TRACEME); getpid(); kill(getpid(), SIGSTOP); exit(0).
STOP_STUB = (
    b'\x48\xc7\xc0\x65\x00\x00\x00'  # ptrace request = TRACEME
    b'\x31\xff\x31\xf6\x31\xd2\x45\x31\xd2\x0f\x05'
    b'\x48\xc7\xc0\x27\x00\x00\x00\x0f\x05'  # getpid
    b'\x48\x89\xc7'
    b'\x48\xc7\xc0\x3e\x00\x00\x00\xbe\x13\x00\x00\x00\x0f\x05'  # kill
    b'\x48\xc7\xc0\x3c\x00\x00\x00\x31\xff\x0f\x05'  # exit
)


def log(*args):
    print(*args, file=sys.stderr, flush=True)


def ptrace(request, pid, data=0, address=None):
    ctypes.set_errno(0)
    result = libc.ptrace(request, pid, address, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), f'ptrace request={request} pid={pid}')
    return result


def peek(pid, address):
    return ptrace(1, pid, address=ctypes.c_void_p(address)) & MASK64  # PEEKDATA


def poke(pid, address, value):
    ptrace(5, pid, ctypes.c_void_p(value), ctypes.c_void_p(address))  # POKEDATA


def get_registers(pid):
    registers = Registers()
    ptrace(12, pid, ctypes.byref(registers))  # GETREGS
    return registers


def set_registers(pid, registers):
    ptrace(13, pid, ctypes.byref(registers))  # SETREGS


def pidfd_open(pid):
    if hasattr(os, 'pidfd_open'):
        return os.pidfd_open(pid)
    # Linux x86-64 pidfd_open syscall.  Failure is intentionally fatal: the
    # test must not fall back to a potentially reused integer PID.
    fd = libc.syscall(434, pid, 0)
    if fd < 0:
        raise OSError(ctypes.get_errno(), 'pidfd_open')
    return fd


def pidfd_signal(fd, sig):
    if hasattr(signal, 'pidfd_send_signal'):
        signal.pidfd_send_signal(fd, sig)
        return
    result = libc.syscall(424, fd, sig, None, 0)  # pidfd_send_signal
    if result != 0:
        raise OSError(ctypes.get_errno(), 'pidfd_send_signal')


class ElfImage:
    """Minimal ELF64 program-header reader for executable PT_LOAD segments."""

    def __init__(self, path):
        self.data = open(path, 'rb').read()
        if self.data[:4] != b'\x7fELF' or self.data[4] != 2 or self.data[5] != 1:
            raise AssertionError('expected a little-endian ELF64 executable')
        phoff = int.from_bytes(self.data[32:40], 'little')
        phentsize = int.from_bytes(self.data[54:56], 'little')
        phnum = int.from_bytes(self.data[56:58], 'little')
        self.segments = []
        for index in range(phnum):
            at = phoff + index * phentsize
            if int.from_bytes(self.data[at:at + 4], 'little') != 1:  # PT_LOAD
                continue
            self.segments.append({
                'offset': int.from_bytes(self.data[at + 8:at + 16], 'little'),
                'vaddr': int.from_bytes(self.data[at + 16:at + 24], 'little'),
                'filesz': int.from_bytes(self.data[at + 32:at + 40], 'little'),
                'flags': int.from_bytes(self.data[at + 4:at + 8], 'little'),
            })
        self.executable = [s for s in self.segments if s['flags'] & 1]
        if not self.executable:
            raise AssertionError('ELF has no executable PT_LOAD segment')

    def occurrences(self, needle):
        found = []
        for segment in self.executable:
            start = segment['offset']
            end = start + segment['filesz']
            at = self.data.find(needle, start, end)
            while at >= 0:
                found.append((at, segment['vaddr'] + at - start))
                at = self.data.find(needle, at + 1, end)
        return found

    def payload_call(self, marker_address):
        """Find the unique relative call to the emitted __rt_sched_store."""
        store_addresses = {address for _, address in self.occurrences(STORE_HELPER)}
        if not store_addresses:
            raise AssertionError('emitted __rt_sched_store helper was not found')
        candidates = []
        for segment in self.executable:
            start = segment['offset']
            end = start + segment['filesz']
            for at in range(start, end - 4):
                if self.data[at] != 0xE8:  # call rel32
                    continue
                displacement = int.from_bytes(self.data[at + 1:at + 5], 'little', signed=True)
                next_address = segment['vaddr'] + at + 5 - start
                target = next_address + displacement
                if target in store_addresses:
                    candidates.append((at, next_address - 5, target))
        # A false E8 byte inside an immediate is possible in a byte scan.  The
        # protocol has one payload call immediately before its valid marker;
        # requiring one nearby candidate makes an ambiguous image fail closed.
        nearby = [c for c in candidates
                  if 0 < marker_address - c[1] <= 512]
        if len(nearby) != 1:
            raise AssertionError(f'expected one payload call before marker, got {nearby!r}; '
                                 f'all candidates={candidates!r}')
        offset, address, _ = nearby[0]
        return offset, address


def poke_byte(pid, address, value):
    """Replace one byte without issuing an unaligned ptrace word access."""
    aligned = address & ~7
    shift = (address - aligned) * 8
    old = peek(pid, aligned)
    mask = 0xFF << shift
    poke(pid, aligned, (old & ~mask) | ((value & 0xFF) << shift))


def write_stub(pid, address, stub):
    offset = 0
    while offset < len(stub):
        aligned = (address + offset) & ~7
        skip = address + offset - aligned
        old = peek(pid, aligned)
        buffer = bytearray(old.to_bytes(8, 'little'))
        count = min(8 - skip, len(stub) - offset)
        buffer[skip:skip + count] = stub[offset:offset + count]
        poke(pid, aligned, int.from_bytes(buffer, 'little'))
        offset += count


def main():
    if len(sys.argv) not in (3, 4):
        raise SystemExit('usage: linux_parallel_live_stop.py live_stopped EXECUTABLE [REPORT]')
    mode, executable = sys.argv[1:3]
    report_path = sys.argv[3] if len(sys.argv) == 4 else '/tmp/golda_parallel_live_stop.json'
    if mode != 'live_stopped':
        raise SystemExit(f'unexpected mode {mode}')

    image = ElfImage(executable)
    markers = image.occurrences(MARKER)
    if len(markers) != 1:
        raise AssertionError(f'expected one valid-marker store, got {markers!r}')
    marker_offset, marker_address = markers[0]
    call_offset, call_address = image.payload_call(marker_address)
    log(f'live-stop patch call={call_address:#x} marker={marker_address:#x}')

    # PR_SET_CHILD_SUBREAPER makes orphaned workers waitable by this harness
    # after the emitted parent exits, without weakening the parent's joins.
    if libc.prctl(36, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), 'PR_SET_CHILD_SUBREAPER')

    report = {
        'mode': mode,
        'root': None,
        'exit': None,
        'workers': {},
        'root_waits': [],
        'stopped_status': None,
        'payload_at_stop': None,
        'marker_at_stop': None,
        'payload_after_stopped_wait': None,
        'marker_after_stopped_wait': None,
        'root_terminal_joins': {},
        'cleanup_terminal_joins': {},
        'accounting': {},
        'accounting_ok': False,
        'error': None,
    }
    root = os.fork()
    if root == 0:
        ptrace(0, 0)  # PTRACE_TRACEME
        os.kill(os.getpid(), signal.SIGSTOP)
        os.execv(executable, [executable])
        os._exit(9)
    report['root'] = root
    workers = {}
    root_state = {'entering': True, 'restart_pending': False,
                  'restart_key': None, 'entry_key': None, 'current': None,
                  'wait_pid': 0, 'status_ptr': 0, 'affinity_ptr': 0}
    target = None
    target_pending = False
    breakpoint_armed = False
    breakpoint_word_address = None
    original_word = None
    payload_pointer = None
    root_done = False
    root_status = None
    failed = False

    def fail(message):
        nonlocal failed
        failed = True
        report['error'] = message
        log('ERROR', message)

    def watchdog(_sig, _frame):
        raise TimeoutError('live SIGSTOP harness exceeded 20 seconds')

    signal.signal(signal.SIGALRM, watchdog)
    signal.alarm(20)
    try:
        _, status = os.waitpid(root, 0)
        if not os.WIFSTOPPED(status):
            raise AssertionError(f'initial tracee status {status:#x}')
        ptrace(0x4200, root, 0x1 | 0x2 | 0x100000)  # SYSCALL GOOD|FORK|EXITKILL
        ptrace(24, root)  # PTRACE_SYSCALL

        while not root_done:
            got, status = os.waitpid(-1, 0)
            if got == root and (os.WIFEXITED(status) or os.WIFSIGNALED(status)):
                root_done = True
                root_status = status
                report['exit'] = os.waitstatus_to_exitcode(status)
                break
            if got not in workers and got != root:
                # Normally the parent fork event precedes the child's initial
                # stop.  Never leave an untracked traced child behind if the
                # kernel orders the events differently.
                fail(f'unobserved fork event for pid {got}')
                try:
                    ptrace(17, got, 0)  # DETACH
                except OSError:
                    pass
                continue
            event = status >> 16
            sig = os.WSTOPSIG(status) if os.WIFSTOPPED(status) else None
            if os.WIFEXITED(status) or os.WIFSIGNALED(status):
                fail(f'unexpected traced worker terminal event pid={got} status={status:#x}')
                break

            if got == root and event == 1:  # PTRACE_EVENT_FORK
                message = ctypes.c_ulong()
                ptrace(0x4201, got, ctypes.byref(message))  # GETEVENTMSG
                child = message.value
                fd = pidfd_open(child)
                workers[child] = {'fd': fd, 'terminal': False}
                report['workers'][str(child)] = {'pidfd_open': True}
                if target is None and not target_pending:
                    target = child
                    target_pending = True
                ptrace(24, got)
                continue

            if got != root and got in workers and sig == signal.SIGSTOP:
                if got == target and target_pending and not breakpoint_armed:
                    # The new child is stopped before its first instruction.
                    # Arm a breakpoint at the payload call, not at exec or at
                    # the harness's initial SIGSTOP.
                    breakpoint_word_address = call_address & ~7
                    original_word = peek(got, breakpoint_word_address)
                    poke_byte(got, call_address, 0xCC)
                    breakpoint_armed = True
                    ptrace(7, got, 0)  # CONT
                    log('payload breakpoint armed', got)
                    continue
                # Other workers need no tracer.  Detach resumes them and they
                # publish their records normally.
                ptrace(17, got, 0)  # DETACH
                log('detached non-target worker', got)
                continue

            if got == target and breakpoint_armed and sig == signal.SIGTRAP:
                registers = get_registers(got)
                if registers.rip != call_address + 1:
                    fail(f'unexpected payload breakpoint RIP {registers.rip:#x}')
                    break
                payload_pointer = registers.rdi
                if not payload_pointer or payload_pointer & 7:
                    fail(f'invalid payload pointer {payload_pointer:#x}')
                    break
                report['payload_at_stop'] = peek(got, payload_pointer) & MASK64
                report['marker_at_stop'] = peek(got, payload_pointer + 8) & MASK64
                if report['payload_at_stop'] != 0 or report['marker_at_stop'] != 0:
                    fail('payload or valid marker was published before the live stop')
                    break
                # Restore the breakpoint, rewind RIP, and replace only this
                # child's private instruction stream.  No wait status is
                # written by the tracer anywhere in this path.
                poke(got, breakpoint_word_address, original_word)
                registers.rip = call_address
                set_registers(got, registers)
                write_stub(got, call_address, STOP_STUB)
                ptrace(17, got, 0)  # DETACH; resumes into the real SIGSTOP stub
                breakpoint_armed = False
                target_pending = False
                log('real SIGSTOP stub installed and detached', got)
                continue

            if got == root and sig == (signal.SIGTRAP | 0x80):
                registers = get_registers(got)
                signed_rax = ctypes.c_longlong(registers.rax).value
                if root_state['entering']:
                    if root_state['restart_pending']:
                        same_operation = (
                            (registers.orig_rax, registers.rip, registers.rdi,
                             registers.rsi, registers.rdx, registers.r10,
                             registers.r8, registers.r9)
                            == root_state['restart_key']
                        )
                        if signed_rax == -38 and same_operation:  # -ENOSYS
                            # The kernel's restarted entry is the same wait,
                            # not a second logical join.
                            root_state['restart_pending'] = False
                            root_state['current'] = registers.orig_rax
                            root_state['entry_key'] = root_state['restart_key']
                            root_state['entering'] = False
                            ptrace(24, got)
                            continue
                        if signed_rax != -38:
                            root_state['entering'] = True
                            ptrace(24, got)
                            continue
                    root_state['current'] = registers.orig_rax
                    root_state['entry_key'] = (
                        registers.orig_rax, registers.rip, registers.rdi,
                        registers.rsi, registers.rdx, registers.r10,
                        registers.r8, registers.r9,
                    )
                    if registers.orig_rax == 61:  # wait4
                        root_state['wait_pid'] = registers.rdi
                        root_state['status_ptr'] = registers.rsi
                    elif registers.orig_rax == 204:  # sched_getaffinity
                        root_state['affinity_ptr'] = registers.rdx
                    root_state['entering'] = False
                    ptrace(24, got)
                    continue

                if -526 <= signed_rax <= -512:  # ERESTART*
                    root_state['restart_pending'] = True
                    root_state['restart_key'] = root_state['entry_key']
                    root_state['entering'] = True
                    ptrace(24, got)
                    continue

                current = root_state['current']
                if current == 61:
                    return_code = signed_rax
                    waited_pid = root_state['wait_pid']
                    status_pointer = root_state['status_ptr']
                    if return_code == waited_pid and waited_pid > 0 and status_pointer:
                        value = peek(got, status_pointer) & 0xFFFFFFFF
                        report['root_waits'].append({
                            'pid': waited_pid, 'rc': return_code, 'status': value,
                        })
                        if (os.WIFSTOPPED(value)
                                and os.WSTOPSIG(value) == signal.SIGSTOP
                                and waited_pid == target):
                            report['stopped_status'] = {
                                'pid': waited_pid, 'status': value,
                                'signal': os.WSTOPSIG(value),
                            }
                            report['payload_after_stopped_wait'] = peek(got, payload_pointer) & MASK64
                            report['marker_after_stopped_wait'] = peek(got, payload_pointer + 8) & MASK64
                            if (report['payload_after_stopped_wait'] != 0
                                    or report['marker_after_stopped_wait'] != 0):
                                fail('payload or marker changed after the stopped wait')
                            log('REAL KERNEL STOPPED STATUS', waited_pid, hex(value))
                            # This is not a terminal join.  Clean up the known
                            # child through its identity-bearing pidfd; the
                            # final reap below remains exactly once.
                            pidfd_signal(workers[waited_pid]['fd'], signal.SIGCONT)
                            pidfd_signal(workers[waited_pid]['fd'], signal.SIGKILL)
                        elif os.WIFEXITED(value) or os.WIFSIGNALED(value):
                            key = str(waited_pid)
                            report['root_terminal_joins'][key] = (
                                report['root_terminal_joins'].get(key, 0) + 1)
                            workers[waited_pid]['terminal'] = True
                elif current == 204 and root_state['affinity_ptr'] and signed_rax > 0:
                    # Test-only affinity setup: four workers, independent of
                    # the CI host's CPU count.  This is not a wait-status edit.
                    poke(got, root_state['affinity_ptr'], (1 << 4) - 1)
                    registers.rax = 8
                    set_registers(got, registers)
                root_state['entering'] = True
                ptrace(24, got)
                continue

            # Plain exec/signal stops are not syscall-entry or exit events.
            ptrace(24, got, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)

        if report['stopped_status'] is None:
            fail('the emitted parent did not observe a real SIGSTOP wait status')
        if len(workers) != 4:
            fail(f'expected four tracked workers, got {len(workers)}')
        waited = {entry['pid'] for entry in report['root_waits']}
        if waited != set(workers):
            fail(f'waited PID set differs from recorded workers: {waited} != {set(workers)}')
    except BaseException as error:
        fail(repr(error))
    finally:
        signal.alarm(0)
        # Stop the emitted parent first so it cannot concurrently reap a
        # cleanup worker.  On the normal path root_done is already true.
        if not root_done:
            try:
                os.kill(root, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                os.waitpid(root, 0)
            except ChildProcessError:
                pass
        for worker, state in workers.items():
            if not state['terminal']:
                try:
                    pidfd_signal(state['fd'], signal.SIGCONT)
                except (ProcessLookupError, OSError):
                    pass
                try:
                    pidfd_signal(state['fd'], signal.SIGKILL)
                except (ProcessLookupError, OSError):
                    pass
        # A root-reaped worker gives ECHILD and is not counted again.  A
        # reparented stopped worker is reaped here exactly once.
        for worker, state in workers.items():
            if state['terminal']:
                continue
            try:
                got, status = os.waitpid(worker, 0)
                if got == worker and (os.WIFEXITED(status) or os.WIFSIGNALED(status)):
                    key = str(worker)
                    report['cleanup_terminal_joins'][key] = (
                        report['cleanup_terminal_joins'].get(key, 0) + 1)
            except (ChildProcessError, ProcessLookupError):
                pass
            try:
                os.close(state['fd'])
            except OSError:
                pass
        report['root_status'] = root_status
        report['accounting'] = {}
        for worker in workers:
            key = str(worker)
            root_joins = report['root_terminal_joins'].get(key, 0)
            cleanup_joins = report['cleanup_terminal_joins'].get(key, 0)
            report['accounting'][key] = root_joins + cleanup_joins
            if worker == target:
                if root_joins != 0 or cleanup_joins != 1:
                    fail(f'stopped worker terminal accounting is not exactly once: {key}')
            elif root_joins != 1 or cleanup_joins != 0:
                fail(f'non-stopped worker was not joined exactly once by its parent: {key}')
        report['accounting_ok'] = (
            not failed and report['exit'] == 0 and report['stopped_status'] is not None
            and len(workers) == 4
            and all(count == 1 for count in report['accounting'].values()))
        if not report['accounting_ok']:
            failed = True
        with open(report_path, 'w', encoding='utf-8') as output:
            json.dump(report, output, indent=2, sort_keys=True)
        log('REPORT', json.dumps(report, sort_keys=True))

    if failed or not report['accounting_ok'] or report['exit'] != 0:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
