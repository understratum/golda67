#!/usr/bin/env python3
"""R1 fresh-environment check (Agent 5 / contract C4, C1 evidence).

Proves one narrow claim with an artifact instead of a sentence:

    The binaries the integrated Golda driver produces, and the driver binary
    itself, perform the whole chain (load a multi-file project with spaces and
    UTF-8 in the paths, publish the deterministic bundle and source map, publish
    the executable artifact, run the child, capture stdout/stderr) WITHOUT
    executing cargo, rustc, python, gcc or any other toolchain helper.

Method. A directory of TRAP executables is created and becomes the only PATH
entry for the checked processes (the process environment is otherwise empty).
Every trap is a POSIX shell script that appends its own name to a log file and
exits 127. If the checked binary resolves any of those names through PATH, the
log gains a line and the check fails. A positive control runs one trap directly
first, so an empty log can only mean "nothing was invoked", never "the traps
were inert".

Two claims are reported separately, because they are different claims:

  no_helper_executed      hard claim, proven by the traps. This is the one the
                          R1 exit criterion E-9/C4 needs.
  default_path_helpers    audit of the machine's DEFAULT PATH for the same
                          names. Informational: this image legitimately ships
                          python3/cc/gcc (this very harness is Python), so a
                          present helper is reported, not hidden. Use
                          --deny-default-path to make any presence a failure
                          when the claim being certified is the environment
                          itself rather than the binaries.

The B0 build step (compiling the driver with the temporary Rust compiler) is the
trusted builder and is deliberately excluded from the trap environment: it is the
bootstrap, not a capability claim of the produced binaries. It is still recorded
in the receipt so a reader can see exactly what was trusted.

Usage:
    python3 selfhost/tools/r1_fresh_env_check.py \
        [--binary PATH ...] [--compiler PATH] [--json OUT] [--work DIR]
        [--tier O0] [--deny-default-path]

With --compiler the tool compiles selfhost/driver/project_driver.gld itself at
the requested tiers; otherwise every --binary must already be a built driver.
Exit status 0 means the fresh-environment claim holds.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DRIVER_SOURCE = os.path.join(REPO, "selfhost", "driver", "project_driver.gld")
SCHEMA = "golda.r1.fresh-env.v1"

# Names that must never be reachable by the produced binaries.
HELPERS = [
    "cargo", "rustc", "rustup", "gcc", "cc", "g++", "c++", "clang", "clang++",
    "ld", "ld.lld", "gold", "make", "cmake", "ninja", "python", "python2",
    "python3", "pip", "pip3", "golda",
]

STOCK_PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
KEY_HELPERS = ["cargo", "rustc", "rustup", "python", "python3", "gcc", "cc", "ld"]

TRAP_TEMPLATE = "#!/bin/sh\nprintf '%s\\n' '{name}' >> '{log}'\nexit 127\n"


def sha256(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 16), b""):
            digest.update(block)
    return digest.hexdigest()


def elf_audit(path: str) -> dict:
    """Standalone emitted images must be static: no loader, no dynamic relocations.

    A PT_INTERP segment would hand control to ld.so, which resolves libraries at
    run time; PT_DYNAMIC would mean the same. Both are rejected here so the fresh
    -environment claim is not silently weakened by a dynamically linked image.
    """
    with open(path, "rb") as handle:
        head = handle.read(64)
        if len(head) < 64 or head[:4] != b"\x7fELF":
            raise ValueError(f"{path}: not an ELF image")
        e_type = struct.unpack_from("<H", head, 16)[0]
        e_machine = struct.unpack_from("<H", head, 18)[0]
        e_phoff = struct.unpack_from("<Q", head, 32)[0]
        e_phentsize = struct.unpack_from("<H", head, 54)[0]
        e_phnum = struct.unpack_from("<H", head, 56)[0]
        handle.seek(e_phoff)
        table = handle.read(e_phentsize * e_phnum)
    kinds = []
    for index in range(e_phnum):
        offset = index * e_phentsize
        kinds.append(struct.unpack_from("<I", table, offset)[0])
    return {
        "e_type": e_type,
        "e_machine": e_machine,
        "program_header_count": e_phnum,
        "segment_types": kinds,
        "has_pt_interp": 3 in kinds,
        "has_pt_dynamic": 2 in kinds,
        "static": e_type == 2 and 3 not in kinds and 2 not in kinds,
    }


def write_traps(directory: str) -> list:
    log = os.path.join(directory, "invoked.log")
    for name in HELPERS:
        target = os.path.join(directory, name)
        with open(target, "w") as handle:
            handle.write(TRAP_TEMPLATE.format(name=name, log=log))
        os.chmod(target, 0o755)
    return sorted(
        entry for entry in os.listdir(directory) if entry != "invoked.log"
    )


def positive_control(trap_dir: str, log: str) -> dict:
    """Run one trap directly: proves the trap records and exits 127."""
    probe = subprocess.run(
        [os.path.join(trap_dir, "cargo")],
        capture_output=True,
        env={"PATH": trap_dir},
    )
    recorded = ""
    if os.path.exists(log):
        with open(log) as handle:
            recorded = handle.read().strip()
        os.remove(log)
    return {
        "exit": probe.returncode,
        "recorded": recorded,
        "ok": probe.returncode == 127 and recorded == "cargo",
    }


def build_driver(compiler: str, work: str, tier: str) -> str:
    output = os.path.join(work, f"project-driver-{tier}")
    subprocess.run(
        [compiler, "build", f"-{tier}", DRIVER_SOURCE, "-o", output],
        check=True,
        capture_output=True,
    )
    return output


def build_ready_child(compiler: str, work: str) -> str:
    """A child that asserts the driver really gave it an empty environment."""
    source = os.path.join(work, "child.gld")
    with open(source, "w") as handle:
        handle.write(
            "fn main() -> int {\n"
            "    assert(host_env_count() == 0)\n"
            '    assert(host_arg_count() == 3)\n'
            '    assert(host_arg_at(1) == "a b")\n'
            "    assert(host_read_byte(0) == 256)\n"
            "    let mut data: [u8; 1024] = [u8(0); 1024]\n"
            "    for i in 0..1024 { data[i] = u8(i % 256) }\n"
            "    for i in 0..80 {\n"
            "        assert(host_write(1, &data, 0, 1024) == 1024)\n"
            "        assert(host_write(2, &data, 0, 1024) == 1024)\n"
            "    }\n"
            "    return 37\n"
            "}\n"
        )
    output = os.path.join(work, "ready executable")
    subprocess.run(
        [compiler, "build", "-O0", source, "-o", output],
        check=True,
        capture_output=True,
    )
    return output


def write_project(work: str) -> str:
    """Multi-file project whose names contain spaces and non-ASCII bytes.

    One dependency is imported twice: the loader must deduplicate it by
    (st_dev, st_ino) and the binding pass must re-open both names under one root.
    """
    nested = os.path.join(work, "проект sub dir")
    os.makedirs(nested, exist_ok=True)
    first = os.path.join(nested, "на模块 1.gld")
    second = os.path.join(nested, "модуль 2.gld")
    with open(first, "w") as handle:
        handle.write("// module one\nimport std.math\n")
    with open(second, "w") as handle:
        handle.write("// module two\n")
    entry = os.path.join(work, "глав ный.gld")
    with open(entry, "w") as handle:
        handle.write('import "проект sub dir/на模块 1.gld"\n')
        handle.write('import "проект sub dir/модуль 2.gld"\n')
        handle.write('import "проект sub dir/на模块 1.gld"\n')
        handle.write("// root\n")
    return entry


def run_fresh(binary: str, arguments: list, work: str, trap_dir: str) -> dict:
    process = subprocess.run(
        [binary] + arguments,
        capture_output=True,
        cwd=work,
        # Empty environment plus a PATH that contains ONLY the traps.
        env={"PATH": trap_dir},
    )
    return {
        "argv": [os.path.basename(binary)] + arguments,
        "exit": process.returncode,
        "stdout": process.stdout.decode("utf-8", "replace"),
        "stderr": process.stderr.decode("utf-8", "replace"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", action="append", default=[],
                        help="built driver binary to check (repeatable)")
    parser.add_argument("--compiler", help="B0 golda compiler used to build the driver")
    parser.add_argument("--tier", action="append", default=[],
                        choices=["O0", "O1", "O2", "O3"],
                        help="tier to build with --compiler (repeatable)")
    parser.add_argument("--json", default=os.path.join(REPO, "tmp_bench", "r1_fresh_env", "receipt.json"))
    parser.add_argument("--work", help="keep artifacts in this directory")
    parser.add_argument("--deny-default-path", action="store_true",
                        help="fail if any audited helper exists on the default PATH")
    parser.add_argument("--stock-path", default=STOCK_PATH,
                        help="the default PATH a fresh shell gets; audited for helpers")
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()

    owned = None
    if args.work:
        work = os.path.abspath(args.work)
        os.makedirs(work, exist_ok=True)
    else:
        owned = tempfile.mkdtemp(prefix="golda_fresh_env_")
        work = owned

    receipt = {"schema": SCHEMA, "created_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "failures": []}
    failures = receipt["failures"]

    try:
        binaries = list(args.binary)
        if args.compiler:
            tiers = args.tier or ["O0", "O3"]
            receipt["builder"] = {
                "kind": "temporary B0 rust compiler",
                "path": os.path.abspath(args.compiler),
                "note": "trusted bootstrap, runs OUTSIDE the trap environment; "
                        "not part of the claim about produced binaries",
                "source": os.path.relpath(DRIVER_SOURCE, REPO),
                "tiers": tiers,
            }
            for tier in tiers:
                binaries.append(build_driver(args.compiler, work, tier))
        if not binaries:
            failures.append("no driver binary: pass --binary or --compiler")
            receipt["binaries"] = []
            receipt["verdict"] = "FAIL"
            emit(receipt, args.json)
            return 1

        # PATH audits. Two different questions, reported separately:
        #   stock PATH  - what a fresh shell resolves (the environment claim)
        #   inherited   - what this harness process happens to see
        stock = {}
        for name in HELPERS:
            found = shutil.which(name, path=args.stock_path)
            if found:
                stock[name] = found
        inherited_path = os.environ.get("PATH", "")
        inherited = {}
        for name in HELPERS:
            found = shutil.which(name, path=inherited_path)
            if found:
                inherited[name] = found
        receipt["stock_path"] = args.stock_path
        receipt["stock_path_helpers"] = stock
        receipt["stock_path_key_helpers"] = {
            name: ("present" if name in stock else "absent") for name in KEY_HELPERS}
        receipt["stock_path_clean"] = not stock
        receipt["inherited_path"] = inherited_path
        receipt["inherited_path_helpers"] = inherited
        if args.deny_default_path and stock:
            failures.append(f"helpers present on the stock PATH: {sorted(stock)}")

        trap_dir = os.path.join(work, "trap bin")
        os.makedirs(trap_dir, exist_ok=True)
        log = os.path.join(trap_dir, "invoked.log")
        if os.path.exists(log):
            os.remove(log)
        receipt["traps"] = {
            "directory": os.path.relpath(trap_dir, work),
            "names": write_traps(trap_dir),
            "positive_control": positive_control(trap_dir, log),
        }
        if not receipt["traps"]["positive_control"]["ok"]:
            failures.append("trap positive control did not record the invocation")

        entry = write_project(work)
        receipt["project"] = {
            "entry": os.path.relpath(entry, work),
            "entry_sha256": sha256(entry),
            "names_contain_spaces": True,
            "names_contain_non_ascii": True,
        }

        ready = None
        if args.compiler:
            ready = build_ready_child(args.compiler, work)
            receipt["ready_child"] = {
                "path": os.path.relpath(ready, work),
                "sha256": sha256(ready),
                "elf": elf_audit(ready),
            }
        else:
            # Without a compiler the ready input is a copy of the driver itself:
            # it exits 64 (wrong argc), which is deterministic and needs no helper.
            ready = os.path.join(work, "ready executable")
            shutil.copyfile(binaries[0], ready)
            os.chmod(ready, 0o700)
            receipt["ready_child"] = {"path": os.path.relpath(ready, work),
                                      "note": "copy of the driver binary, exits 64",
                                      "elf": elf_audit(ready)}

        checked = []
        for binary in binaries:
            binary = os.path.abspath(binary)
            tag = os.path.basename(binary)
            out = {
                "path": binary,
                "sha256": sha256(binary),
                "size": os.path.getsize(binary),
                "elf": elf_audit(binary),
            }
            if not out["elf"]["static"]:
                failures.append(f"{tag}: emitted image is not static")
            paths = [os.path.join(work, f"{tag} {name}") for name in
                     ("stage-bundle", "bundle", "stage-map", "map",
                      "stage-exec", "executable", "capture-out", "capture-err")]
            for path in paths:
                if os.path.exists(path):
                    os.remove(path)
            staged = [os.path.join(work, f"{tag} snap {name}") for name in
                      ("stage-bundle", "bundle", "stage-map", "map")]
            snapshot = run_fresh(binary, ["snapshot", entry] + staged, work, trap_dir)
            expected_snapshot = "driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1\n"
            if snapshot["exit"] != 0 or not snapshot["stderr"].endswith(expected_snapshot):
                failures.append(f"{tag}: snapshot did not complete in the fresh environment: {snapshot['stderr'][-200:]}")
            for path in staged[1::2]:
                if not os.path.exists(path):
                    failures.append(f"{tag}: snapshot artifact missing: {os.path.basename(path)}")
            if ready.endswith("driver binary") or receipt["ready_child"].get("note"):
                expected_run_exit, expected_run = 64, "driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 16384\n"
            else:
                expected_run_exit, expected_run = 37, "driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 9472\n"
            run_ready = run_fresh(binary, ["run-ready", entry, ready] + paths + ["a b", ""], work, trap_dir)
            if run_ready["exit"] != expected_run_exit or not run_ready["stderr"].endswith(expected_run):
                failures.append(f"{tag}: run-ready in the fresh environment: exit {run_ready['exit']} {run_ready['stderr'][-200:]}")
            for index in (6, 7):
                if not os.path.exists(paths[index]):
                    failures.append(f"{tag}: capture {index} missing")
            if not os.path.exists(paths[1]) or not os.path.exists(paths[3]):
                failures.append(f"{tag}: run-ready did not publish both artifact names")
            for leftover in [staged[0], staged[2], paths[0], paths[2], paths[4]]:
                if os.path.exists(leftover):
                    failures.append(f"{tag}: staging name survived: {os.path.basename(leftover)}")
            for map_name in (staged[3], paths[3]):
                if not os.path.exists(map_name):
                    failures.append(f"{tag}: source map missing: {os.path.basename(map_name)}")
                    continue
                with open(map_name, "rb") as handle:
                    magic = handle.read(8)
                if magic != b"GLDMAP1\x00":
                    failures.append(f"{tag}: {os.path.basename(map_name)} is not a GLDMAP1 artifact")
            for index in (1, 3, 5):
                mode = os.stat(paths[index]).st_mode & 0o777 if os.path.exists(paths[index]) else None
                out.setdefault("artifact_modes", {})[os.path.basename(paths[index])] = oct(mode) if mode else None
            invoked = []
            if os.path.exists(log):
                with open(log) as handle:
                    invoked = [line.strip() for line in handle if line.strip()]
                os.remove(log)
            if invoked:
                failures.append(f"{tag}: invoked helpers through PATH: {invoked}")
            out["snapshot"] = snapshot
            out["run_ready"] = run_ready
            out["invoked_helpers"] = invoked
            out["artifacts"] = {os.path.basename(path): (
                {"sha256": sha256(path), "size": os.path.getsize(path)}
                if os.path.exists(path) else None) for path in paths + staged}
            checked.append(out)

        receipt["binaries"] = checked
        receipt["no_helper_executed"] = all(not item["invoked_helpers"] for item in checked)
        receipt["verdict"] = "PASS" if not failures else "FAIL"
        receipt["claim"] = (
            "The produced Linux x86-64 driver binaries complete the whole "
            "project chain with an empty environment and a PATH containing only "
            "trap executables: none of cargo, rustc, python or gcc was executed."
        )
        receipt["not_claimed"] = [
            "source -> executable compilation (still stage R4+; run-ready takes a ready executable)",
            "Windows driver parity (contract C3: native Windows is NOT_RUN)",
            "the B0 compiler itself (temporary Rust bootstrap, trusted by definition)",
        ]
        emit(receipt, args.json)
        for line in report(receipt):
            print(line)
        return 0 if not failures else 1
    finally:
        if owned:
            shutil.rmtree(owned, ignore_errors=True)


def emit(receipt: dict, destination: str) -> None:
    os.makedirs(os.path.dirname(os.path.abspath(destination)), exist_ok=True)
    with open(destination, "w") as handle:
        json.dump(receipt, handle, indent=2, sort_keys=True)
        handle.write("\n")
    receipt["receipt_path"] = os.path.abspath(destination)


def report(receipt: dict) -> list:
    lines = [f"fresh-env check: {receipt['verdict']}"]
    lines.append(f"  no helper executed : {receipt.get('no_helper_executed')}")
    lines.append(f"  stock PATH helpers : {receipt.get('stock_path_key_helpers')}")
    lines.append(f"  stock PATH clean   : {receipt.get('stock_path_clean')} "
                 f"({', '.join(sorted(receipt.get('stock_path_helpers', {}))) or 'none found'})")
    for item in receipt.get("binaries", []):
        lines.append(f"  {os.path.basename(item['path'])}: sha256 {item['sha256'][:12]} "
                     f"static={item['elf']['static']} invoked={item['invoked_helpers'] or 'none'}")
    for failure in receipt.get("failures", []):
        lines.append(f"  FAIL {failure}")
    lines.append(f"  receipt: {receipt.get('receipt_path')}")
    return lines


if __name__ == "__main__":
    sys.exit(main())
