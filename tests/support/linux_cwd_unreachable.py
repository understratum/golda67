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

* exit 0 - the dance ran; report has ``"available": true`` plus
  ``marker``/``marker_ok`` (raw getcwd probe) and ``exit`` (exe code);
* exit 2 - the environment forbids it; report has ``"available": false``
  with ``reason``/``child_exit`` (e.g. EPERM from unshare) - callers
  treat this as a skip, never as a test failure;
* exit 1 - internal error; report carries ``"error"`` with the traceback.

This is a test-only harness: a capability-gated complement to the
deterministic ptrace-injection tests, not a property of the Golda API.
"""

from __future__ import annotations

import argparse
import ctypes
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
    """The environment does not allow the namespace+chroot dance."""

    def __init__(self, reason: str, child_exit: int | None = None):
        super().__init__(reason)
        self.reason = reason
        self.child_exit = child_exit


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


def enter_unreachable(root: str, action) -> int:
    """Fork a child that unshares user+mount ns, chroots to *root* (cwd
    stays at the real root, hence disconnected) and runs *action* (a
    zero-arg callable in the child). Returns the child's exit code.

    Raises UnshareUnavailable when the environment forbids the dance; in
    that case no id map file is written for an unready child."""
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
        os.chdir("/")
        os.chroot(root)
        try:
            action()
        except OSError:
            os._exit(113)
        os._exit(0)
    # parent --------------------------------------------------------
    os.close(ready_w)
    os.close(go_r)
    reason = None
    try:
        data = os.read(ready_r, 64)
        if data == b"u":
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
                reason = f"writing id maps failed: {exc}"
        elif data.startswith(b"E"):
            errn = int(data[1:] or b"1")
            reason = (
                "unshare(CLONE_NEWUSER|CLONE_NEWNS) failed: "
                f"{os.strerror(errn)} (kernel/container/seccomp policy)"
            )
        else:
            reason = "child exited before signalling readiness (EOF)"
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
    if reason is not None:
        raise UnshareUnavailable(reason, child_exit)
    return child_exit


def main() -> int:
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
