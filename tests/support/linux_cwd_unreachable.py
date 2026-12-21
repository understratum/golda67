#!/usr/bin/env python3
"""Run a Golda test exe with a disconnected working directory.

Reproduces the PR #139 review scenario: after ``chroot`` into a scratch
directory while the process cwd still points at the real root, the kernel
reports the cwd with the ``"(unreachable)/..."`` marker (fs/d_path.c) and
a raw getcwd succeeds with a non-absolute path.

The harness forks a child, unshares ``CLONE_NEWUSER|CLONE_NEWNS``, the
parent maps the child to uid/gid 0 (the portable unprivileged pattern:
the parent writes the child's setgroups/uid_map/gid_map files - and only
after the child confirmed that unshare() completed; if the child never
becomes ready, no map file is touched), then the child does
``chdir("/") + chroot(<root>)`` and either probes getcwd(2) or execs the
given exe. The exe therefore runs with a cwd outside its process root.

The namespace+chroot dance depends on kernel/container/seccomp policy,
so the harness reports availability explicitly instead of crashing:

* exit 0 - the dance ran, the probe child exited cleanly **and**
  produced the disconnected marker; report has ``"available": true``
  plus ``marker``/``marker_ok`` and ``exit`` (exe code);
* exit 2 - the environment forbids it; report has ``"available": false``
  with ``reason``/``child_exit``. Only recognized capability/policy
  cases reach this path - unshare errnos EPERM/ENOSYS/EAGAIN, or the
  child's chdir/chroot being refused with EPERM/EACCES/ENOSYS (child
  exit 112) - callers treat it as a skip, never as a test failure;
* exit 1 - failure: unexpected unshare errno, map-write fault, EOF before
  readiness, chdir/chroot failing unexpectedly (child exit 114), the
  action raising OSError (child exit 113), an unexpected child exit
  code, a missing marker after a clean probe, or any internal error;
  report carries ``"error"`` with the diagnostics. These are NEVER
  reported as availability skips.

``--self-test`` exercises the classification itself (skip vs failure)
and exits0/1; the rust suite runs it automatically.

This is a test-only harness: a capability-gated complement to the
deterministic ptrace-injection tests, not a property of the Golda API.
"""

from __future__ import annotations

import argparse
import ctypes
import errno
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import traceback

CLONE_NEWUSER = 0x10000000
CLONE_NEWNS = 0x00020000
MARKER = "(unreachable)/"


class UnshareUnavailable(Exception):
    """The environment does not allow the namespace+chroot dance.

    Raised ONLY for recognized capability/policy gaps (see
    CAPABILITY_ERRNOS); anything else must surface as HarnessError so a
    capable environment never masks a real failure as a skip."""

    def __init__(self, reason: str, child_exit: int | None = None):
        super().__init__(reason)
        self.reason = reason
        self.child_exit = child_exit


class HarnessError(Exception):
    """Unexpected harness/child failure: must be a diagnosable failure
    (exit1), never classified as an availability skip."""


# Errnos of unshare() that mean "this environment forbids the dance":
# EPERM - seccomp/container policy; ENOSYS - kernel without user
# namespaces; EAGAIN - userns limit exhausted. Any other errno is a bug
# or an unexpected fault and must NOT be skipped.
CAPABILITY_ERRNOS = {errno.EPERM, errno.ENOSYS, errno.EAGAIN}


def classify_unshare_errno(errn: int) -> Exception:
    """Map an unshare() errno to the exception that describes it."""
    text = os.strerror(errn)
    if errn in CAPABILITY_ERRNOS:
        return UnshareUnavailable(
            "unshare(CLONE_NEWUSER|CLONE_NEWNS) failed: "
            f"{text} (kernel/container/seccomp policy, errno {errn})"
        )
    return HarnessError(f"unshare failed with unexpected errno {errn}: {text}")


def ready_exception(data: bytes):
    """Classify a readiness read from the child.

    Returns None when the child confirmed unshare() with b"u"; otherwise
    returns the exception to raise: UnshareUnavailable for recognized
    capability errnos, HarnessError for EOF or anything unexpected."""
    if data == b"u":
        return None
    if data.startswith(b"E"):
        try:
            errn = int(data[1:] or b"1")
        except ValueError:
            return HarnessError(f"malformed readiness signal: {data!r}")
        return classify_unshare_errno(errn)
    return HarnessError(
        f"child exited before signalling readiness (EOF, read={data!r})"
    )


def copy_deps(exe: str, root: str) -> list[str]:
    """Copy the dynamic loader and libraries of *exe* into *root*."""
    try:
        out = subprocess.run(
            ["ldd", exe], capture_output=True, text=True, check=False
        ).stdout
    except OSError:
        return []
    paths: set[str] = set()
    for line in out.splitlines():
        m = re.search(r"=> (/[^ ]+)", line)
        if m:
            paths.add(m.group(1))
        m2 = re.match(r"\s*(/[^ ]+)", line)
        if m2:
            paths.add(m2.group(1))
    copied = []
    for p in sorted(paths):
        dst = os.path.join(root, p.lstrip("/"))
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        try:
            shutil.copy2(p, dst)
            copied.append(p)
        except OSError:
            pass  # e.g. linux-vdso has no file
    return copied


def classify_child_exit(child_exit: int) -> Exception | None:
    """Map post-readiness child exit codes to gate decisions.

    The child reserves distinctive codes for failures after the
    readiness handshake (see ``enter_unreachable``): 112 = chdir/chroot
    refused by capability/policy (recognized -> loud skip), 113 = the
    action itself raised OSError, 114 = chdir/chroot failed
    unexpectedly, and any other non-zero code (including signal deaths)
    is an unexpected failure. Only exit 0 passes; nothing here is ever
    silently swallowed.
    """
    if child_exit == 0:
        return None
    if child_exit == 112:
        return UnshareUnavailable(
            "chdir/chroot refused by environment policy "
            "(EPERM/EACCES/ENOSYS; child exit 112)"
        )
    if child_exit in (113, 114):
        return HarnessError(
            f"post-readiness child failure (child exit {child_exit})"
        )
    return HarnessError(f"unexpected child exit code {child_exit}")


def enter_unreachable(root: str, action) -> int:
    """Fork a child that unshares user+mount ns, chroots to *root* (cwd
    stays at the real root, hence disconnected) and runs *action* (a
    zero-arg callable in the child). Returns the child's exit code.

    Raises UnshareUnavailable when the environment forbids the dance; in
    that case no id map file is written for an unready child. After the
    readiness handshake the child reports chdir/chroot problems through
    distinctive exit codes (112 capability-class, 114 unexpected, 113
    action OSError) which ``classify_child_exit`` converts into the
    corresponding skip/failure exceptions."""
    ready_r, ready_w = os.pipe()
    go_r, go_w = os.pipe()
    pid = os.fork()
    if pid == 0:
        # child ------------------------------------------------------
        os.close(ready_r)
        os.close(go_w)
        libc = ctypes.CDLL("libc.so.6", use_errno=True)
        rc = libc.unshare(CLONE_NEWUSER | CLONE_NEWNS)
        if rc != 0:
            # Tell the parent exactly why we are not ready instead of
            # dying silently (the parent would otherwise see EOF and
            # might write map files anyway).
            try:
                os.write(ready_w, f"E{ctypes.get_errno()}".encode("ascii"))
            finally:
                os._exit(111)
        os.write(ready_w, b"u")
        os.close(ready_w)
        os.read(go_r, 1)  # wait until the parent wrote the id maps
        os.close(go_r)
        try:
            os.chdir("/")
            os.chroot(root)
        except OSError as exc:
            # chdir/chroot sat outside any guard, so an OSError here
            # used to kill the child with a bare interpreter exit 1 and
            # lose the errno (observed on a CI runner as a silent
            # marker_ok=false report). Print the exact error for the
            # harness consumers and exit with a distinctive code the
            # parent classifies: 112 = recognized capability/policy
            # gap (loud skip), 114 = unexpected (diagnosable failure).
            traceback.print_exc()
            os._exit(
                112
                if exc.errno in (errno.EPERM, errno.EACCES, errno.ENOSYS)
                else 114
            )
        try:
            action()
        except OSError:
            os._exit(113)
        os._exit(0)
    # parent --------------------------------------------------------
    os.close(ready_w)
    os.close(go_r)
    failure: Exception | None = None
    try:
        data = os.read(ready_r, 64)
        failure = ready_exception(data)
        if failure is None:
            uid = os.getuid()
            gid = os.getgid()
            try:
                for path, content in (
                    (f"/proc/{pid}/setgroups", "deny"),
                    (f"/proc/{pid}/uid_map", f"0 {uid} 1"),
                    (f"/proc/{pid}/gid_map", f"0 {gid} 1"),
                ):
                    with open(path, "w", encoding="ascii") as fh:
                        fh.write(content)
            except OSError as exc:
                # A map-write failure after a successful unshare is an
                # unexpected fault, not an availability gap.
                failure = HarnessError(f"writing id maps failed: {exc}")
    finally:
        os.close(ready_r)
        # Always release and reap the child so it cannot hang or write
        # map files late, and so diagnostics include its exit code.
        try:
            os.write(go_w, b"x")
        except OSError:
            pass
        os.close(go_w)
        _, st = os.waitpid(pid, 0)
    child_exit = os.waitstatus_to_exitcode(st)
    if failure is None:
        failure = classify_child_exit(child_exit)
    if failure is not None:
        if isinstance(failure, UnshareUnavailable):
            failure.child_exit = child_exit
        raise failure
    return child_exit


def run_self_test() -> int:
    """Automatic checks for the skip/failure classification.

    Covers exactly what review asked to be tested without manual
    steps: recognized capability errnos classify as UnshareUnavailable
    (skip), unexpected errnos, EOF and malformed signals classify as
    HarnessError (failure). Invoked as `--self-test`, itself run by the
    rust test suite."""
    # recognized capability/policy errnos -> availability skip
    for errn in (errno.EPERM, errno.ENOSYS, errno.EAGAIN):
        exc = classify_unshare_errno(errn)
        assert isinstance(exc, UnshareUnavailable), (
            f"errno {errn} must be UnshareUnavailable, got {type(exc).__name__}"
        )
        assert exc.reason and os.strerror(errn) in exc.reason, exc.reason
    # unexpected errnos -> diagnosable failure, never a skip
    for errn in (errno.ENOENT, errno.EINVAL, errno.EFAULT, errno.ERANGE, 999):
        exc = classify_unshare_errno(errn)
        assert isinstance(exc, HarnessError), (
            f"errno {errn} must be HarnessError, got {type(exc).__name__}"
        )
    # readiness classification
    assert ready_exception(b"u") is None, "ready signal must pass"
    assert isinstance(ready_exception(b"E1"), UnshareUnavailable), "EPERM skip"
    assert isinstance(ready_exception(b"E38"), UnshareUnavailable), "ENOSYS skip"
    assert isinstance(ready_exception(b"E11"), UnshareUnavailable), "EAGAIN skip"
    assert isinstance(ready_exception(b"E2"), HarnessError), "ENOENT must fail"
    assert isinstance(ready_exception(b""), HarnessError), "EOF must fail"
    assert isinstance(ready_exception(b"Ebad"), HarnessError), "malformed must fail"
    assert isinstance(ready_exception(b"x"), HarnessError), "garbage must fail"
    # post-readiness child exit classification (chdir/chroot and action
    # failures must never be mistaken for availability)
    assert classify_child_exit(0) is None, "exit 0 must pass"
    assert isinstance(
        classify_child_exit(112), UnshareUnavailable
    ), "capability-class chroot refusal must be the loud skip"
    assert isinstance(classify_child_exit(113), HarnessError), "action OSError must fail"
    assert isinstance(classify_child_exit(114), HarnessError), "unexpected chroot failure must fail"
    assert isinstance(classify_child_exit(20), HarnessError), "unexpected program exit must fail"
    assert isinstance(classify_child_exit(-11), HarnessError), "signal death must fail"
    print("harness self-test OK")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return run_self_test()
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", required=True)
    ap.add_argument("--report", required=True)
    args = ap.parse_args()

    report: dict = {}
    # Test-only knob: deterministically exercise the unavailable path
    # (and the caller's force/skip logic) without needing a seccomp
    # filter or a host that forbids user namespaces.
    if os.environ.get("GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE"):
        report["available"] = False
        report["reason"] = "simulated unavailability (test-only knob)"
        with open(args.report, "w", encoding="utf-8") as fh:
            json.dump(report, fh)
        print(json.dumps(report))
        return 2
    root = tempfile.mkdtemp(prefix="golda-unreachable-")
    try:
        try:
            shutil.copy2(args.exe, os.path.join(root, "exe"))
            report["deps"] = copy_deps(args.exe, root)

            # Probe1: does this environment yield the disconnected marker?
            # The child is chrooted, so it writes to the absolute path
            # "/probe.json" which resolves inside the new root.
            def probe_child() -> None:
                libc = ctypes.CDLL("libc.so.6", use_errno=True)
                buf = ctypes.create_string_buffer(4096)
                libc.getcwd.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
                libc.getcwd.restype = ctypes.c_void_p
                ptr = libc.getcwd(buf, 4096)
                with open("/probe.json", "w", encoding="utf-8") as fh:
                    json.dump(
                        {
                            "ptr_ok": ptr is not None,
                            "data": buf.value.decode("utf-8", "replace"),
                        },
                        fh,
                    )

            report["probe_exit"] = enter_unreachable(root, probe_child)
            probe_file = os.path.join(root, "probe.json")
            if os.path.exists(probe_file):
                with open(probe_file, encoding="utf-8") as fh:
                    report["marker"] = json.load(fh)
            marker = report.get("marker", {}).get("data", "")
            report["marker_ok"] = marker.startswith(MARKER)
            if not report["marker_ok"]:
                # A child that exited cleanly but did not produce the
                # disconnected marker is an unexpected environment
                # failure: never a silent success, never a skip
                # (review: only recognized capability errnos skip).
                raise HarnessError(
                    f"disconnected marker not produced: {report.get('marker')!r}"
                )

            # Probe2: run the exe under the disconnected cwd.
            report["exit"] = enter_unreachable(
                root, lambda: os.execv("/exe", ["/exe"])
            )
            report["available"] = True
        except UnshareUnavailable as exc:
            report["available"] = False
            report["reason"] = exc.reason
            report["child_exit"] = exc.child_exit
        except Exception:
            report["available"] = False
            report["error"] = traceback.format_exc()
            with open(args.report, "w", encoding="utf-8") as fh:
                json.dump(report, fh)
            print(json.dumps(report))
            return 1
    finally:
        shutil.rmtree(root, ignore_errors=True)

    with open(args.report, "w", encoding="utf-8") as fh:
        json.dump(report, fh)
    print(json.dumps(report))
    if not report.get("available"):
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
