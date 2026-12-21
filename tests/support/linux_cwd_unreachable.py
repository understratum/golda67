#!/usr/bin/env python3
"""Run a Golda test exe with a disconnected working directory.

Reproduces the PR #139 review scenario: after ``chroot`` into a scratch
directory while the process cwd still points at the real root, the kernel
reports the cwd with the ``"(unreachable)/..."`` marker (fs/d_path.c) and
a raw getcwd succeeds with a non-absolute path.

The harness forks a child, unshares ``CLONE_NEWUSER|CLONE_NEWNS``, the
parent maps the child to uid/gid 0 (the portable unprivileged pattern:
the parent writes the child's setgroups/uid_map/gid_map files), then the
child does ``chdir("/") + chroot(<root>)`` and either probes getcwd(2)
or execs the given exe. The exe therefore runs with a cwd outside its
process root.

Two probes are recorded in the report JSON:

* ``marker``: one child performs the namespace+chroot dance and calls
  getcwd(2) via ctypes - proves the environment actually yields the
  ``(unreachable)/`` marker (if a kernel ever stops emitting it, the
  report explains a test failure instead of hiding it);
* ``exit``: the exit code of the exe under the disconnected cwd.

This is a test-only harness: it needs user namespaces, which are a
property of the test environment, not of the Golda API.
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

CLONE_NEWUSER = 0x10000000
CLONE_NEWNS = 0x00020000
MARKER = "(unreachable)/"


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

    Handshake: the child signals (pipe A) once unshare() completed, the
    parent then writes the id maps and releases the child (pipe B) - the
    map files are only writable for a process that already unshared."""
    ready_r, ready_w = os.pipe()
    go_r, go_w = os.pipe()
    pid = os.fork()
    if pid == 0:
        # child ------------------------------------------------------
        os.close(ready_r)
        os.close(go_w)
        libc = ctypes.CDLL("libc.so.6", use_errno=True)
        if libc.unshare(CLONE_NEWUSER | CLONE_NEWNS) != 0:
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
    try:
        os.read(ready_r, 1)  # wait for unshare()
        uid = os.getuid()
        gid = os.getgid()
        for path, content in (
            (f"/proc/{pid}/setgroups", "deny"),
            (f"/proc/{pid}/uid_map", f"0 {uid} 1"),
            (f"/proc/{pid}/gid_map", f"0 {gid} 1"),
        ):
            with open(path, "w", encoding="ascii") as fh:
                fh.write(content)
    finally:
        os.close(ready_r)
        # Always release the child so it cannot hang or write late.
        try:
            os.write(go_w, b"x")
        except OSError:
            pass
        os.close(go_w)
        _, st = os.waitpid(pid, 0)
    return os.waitstatus_to_exitcode(st)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", required=True)
    ap.add_argument("--report", required=True)
    args = ap.parse_args()

    report: dict = {}
    root = tempfile.mkdtemp(prefix="golda-unreachable-")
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
    finally:
        shutil.rmtree(root, ignore_errors=True)

    with open(args.report, "w", encoding="utf-8") as fh:
        json.dump(report, fh)
    print(json.dumps(report))
    # The harness itself succeeds even when a probe failed: the report
    # carries the evidence and the caller asserts on it.
    return 0


if __name__ == "__main__":
    sys.exit(main())
