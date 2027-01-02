#!/usr/bin/env python3
"""Measure the real interner's packed-record scan and packed writes.

This is measurement-only slice-8 tooling.  It does not edit or extend the
interner API.  The repository's ``selfhost/core/interner.gld`` remains
read-only; temporary copies are used only to remove its placeholder ``main``
and, for a separate counted build, to add a write marker after the existing
packed ``buf_write`` in ``byte_builder.gld``.

Fixture provenance
------------------
For each N, a temporary O2 setup program calls the real public ``intern``
operation N times with distinct deterministic 8-byte keys.  It does not pack
records or rewrite metadata itself.  The resulting 17-word state and packed
buffer are serialized to a temporary fixture.  The fixture is checked against
the expected bytes and metadata before it is reused.  Benchmark processes load
that fixture outside the timed region, so the quadratic public-replay setup is
not repeated for every sample.  ``--fixture-dir`` can retain and reuse valid
fixtures; the sidecar binds them to the current core and harness contents.

Measured regions and writes
---------------------------
The timing build uses pristine core sources.  Its only timed region is one
public ``intern`` call, bracketed by ``clock_ns()``; fixture loading, key
construction, printing, assertions, and free are outside that region.  A hit
interns the last existing key.  A miss interns a distinct absent key.  Both
start with ``init_with_capacity`` capacity for N+1 records, so a miss does not
conflict with a grow/allocation.

A separate counted build uses the same public interner source but a temporary
copy of ``byte_builder.gld`` which writes one 0xff marker to stderr immediately
after each existing packed ``buf_write`` in ``r2_builder_append_word``.  The
marker channel is not part of the timed build.  Each marker therefore observes
one full 8-byte OwnedBuf word write.  The harness reports write calls, packed
bytes passed to those writes, and bytes/write.  It separately reports the
logical packed-byte append delta.  Metadata writes and host marker writes are
not included in that packed-storage metric.

The default matrix is N=1k/4k/16k/64k, O0/O2, hit/miss, with three consecutive
process runs per cell.  Raw nanosecond samples, wall samples, write samples,
and observed capacity metadata are written to JSON.  A Markdown report can be
written at the same time.

Usage:
    GOLDA=target/debug/golda python3 benchmarks/interner_scan_bench.py \
        --json /tmp/interner-scan.json --markdown /tmp/interner-scan.md

For a small smoke run:
    python3 benchmarks/interner_scan_bench.py --golda /path/to/golda --n 10
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
NS = (1_000, 4_000, 16_000, 64_000)
TIERS = ("O0", "O2")
MODES = ("hit", "miss")
RUNS = 3
KEY_BYTES = 8
HEADER_BYTES = 8
RECORD_BYTES = KEY_BYTES + HEADER_BYTES
MASK32 = (1 << 32) - 1
MASK64 = (1 << 64) - 1
MAIN_MARKER = "fn main() -> int { return 0 }"
FIXTURE_SCHEMA = "golda.interner-public-fixture.v1"
FIXTURE_MAGIC = b"GoldaI1\0"
FIXTURE_HEADER_BYTES = 8 + 8 + 8 + 17 * 8
WRITE_MARKER = b"\xff"


# Two positive 32-bit halves make deterministic, well-distributed binary keys.
# The first half is an odd-multiplicative permutation modulo 2^32, so these
# keys are unique for every index in the benchmark ladder.
def key_bytes(index: int) -> bytes:
    x = ((index + 1) * 2_654_435_761) & MASK32
    y = ((index + 1) * 2_246_822_519 + 3_266_489_917) & MASK32
    return x.to_bytes(4, "big") + y.to_bytes(4, "big")


def source_fingerprint() -> str:
    digest = hashlib.sha256()
    digest.update(FIXTURE_SCHEMA.encode())
    for name in ("interner.gld", "byte_builder.gld", "storage.gld"):
        digest.update(name.encode())
        digest.update((ROOT / "selfhost/core" / name).read_bytes())
    digest.update(Path(__file__).read_bytes())
    return digest.hexdigest()


def git_head() -> str:
    result = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True
    )
    return result.stdout.strip() if result.returncode == 0 else "unknown"


def interner_base() -> str:
    source = (ROOT / "selfhost/core/interner.gld").read_text()
    if source.count(MAIN_MARKER) != 1:
        raise RuntimeError("interner.gld placeholder main changed; update the harness explicitly")
    # Only the temporary measurement copy loses the placeholder main.  The
    # repository's interner.gld is read-only for this slice.
    return source.replace(MAIN_MARKER, "")


def copy_core(directory: Path, instrument_writes: bool = False) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    for source in (ROOT / "selfhost/core").glob("*.gld"):
        text = source.read_text()
        if instrument_writes and source.name == "byte_builder.gld":
            # Count the actual packed append write, not the initialization
            # zeroing or the benchmark's fixture-loading buf_write calls.
            old = "    buf_write(storage, word_index, packed)\n    state[4] = old_len"
            new = (
                "    buf_write(storage, word_index, packed)\n"
                "    host_write_byte(2, 255)\n"
                "    state[4] = old_len"
            )
            if text.count(old) != 1:
                raise RuntimeError("byte_builder packed append write changed; update instrumentation")
            text = text.replace(old, new)
        (directory / source.name).write_text(text)


def build_program(
    golda: str,
    source_text: str,
    tier: str,
    work: Path,
    name: str,
    instrument_writes: bool = False,
) -> Path:
    directory = work / name
    copy_core(directory, instrument_writes=instrument_writes)
    source = directory / f"{name}.gld"
    executable = directory / name
    source.write_text(source_text)
    result = subprocess.run(
        [golda, "build", f"-{tier}", str(source), "-o", str(executable)],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if result.returncode:
        raise RuntimeError(
            f"build failed for {name}:\n{result.stdout}\n{result.stderr}\nsource={source}"
        )
    return executable


def key_helper() -> str:
    return r'''
fn bench_key(index: int, key: &mut [u8]) {
    let mut x = ((index + 1) * 2654435761) % 4294967296
    let mut y = ((index + 1) * 2246822519 + 3266489917) % 4294967296
    let mut j = 0
    while j < 4 {
        key[3 - j] = u8(x % 256)
        key[7 - j] = u8(y % 256)
        x = x / 256
        y = y / 256
        j = j + 1
    }
}
'''


def make_setup_source(base: str, n: int) -> str:
    """Build a fixture exclusively through the public insertion operation."""
    state_prints = "\n".join(f"    println(state[{i}])" for i in range(17))
    return base + key_helper() + f'''
fn bench_public_insert(
    storage: OwnedBuf,
    state: &mut [int],
    index: int,
    n: int,
) -> OwnedBuf {{
    let mut key: [u8; 8] = [u8(0); 8]
    bench_key(index, &mut key)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let result = intern(storage, state, &key, root)
    assert(result.error == 0)
    assert(result.id.owner_id == 7 and result.id.epoch == 1)
    assert(result.id.index == index)
    assert(state[1] == index + 1)
    assert(state[2] == (index + 1) * 16)
    assert(state[3] == index + 1)
    assert(state[8] == state[2])
    assert(state[9] == (n + 1) * 16)
    let next = result.storage
    assert(buf_len(next) == 2 * (n + 1))
    return next
}}

fn main() -> int {{
    let mut state: [int; INTERN_STATE_WORDS] = [0; INTERN_STATE_WORDS]
    let n = {n}
    assert(n > 0)
    let initialized = init_with_capacity(&mut state, 7, (n + 1) * 16)
    assert(initialized.error == 0)
    let mut storage = initialized.storage
    let mut i = 0
    while i < n {{
        storage = bench_public_insert(storage, &mut state, i, n)
        i = i + 1
    }}
    assert(state[1] == n)
    assert(state[2] == n * 16)
    assert(state[3] == n)
    assert(state[16] == 1)
    println("GOLDA_INTERNAL_FIXTURE_V1")
    println(n)
    println(buf_len(storage))
{state_prints}
    i = 0
    while i < buf_len(storage) {{
        println(buf_read(storage, i, 0))
        i = i + 1
    }}
    assert(free_interner(storage, &mut state) == 0)
    return 0
}}
'''


def fixture_loader_helper(n: int) -> str:
    state_loads = "\n".join(
        f"    state[{i}] = bench_read_word(fd, {24 + i * 8})" for i in range(17)
    )
    magic = int.from_bytes(FIXTURE_MAGIC, "little", signed=True)
    return f'''
fn bench_read_word(fd: int, offset: int) -> int {{
    // host_read's offset is a destination-slice bound, not a file offset.
    // Calls are made sequentially, so the descriptor position advances by 8.
    assert(offset >= 0)
    let mut raw: [u8; 8] = [u8(0); 8]
    let got = host_read(fd, &mut raw, 0, 8)
    assert(got == 8)
    let mut word = 0
    let mut j = 0
    while j < 8 {{
        word = word | (i64(raw[j & 7]) << (j * 8))
        j = j + 1
    }}
    return word
}}

fn bench_load(path: str, state: &mut [int], n: int, words: int) -> OwnedBuf {{
    let initialized = init_with_capacity(state, 7, (n + 1) * 16)
    assert(initialized.error == 0)
    let storage = initialized.storage
    assert(buf_len(storage) == words)
    assert(state[9] == (n + 1) * 16)
    let fd = host_open(path, 0)
    assert(fd >= 0)
    assert(bench_read_word(fd, 0) == {magic})
    assert(bench_read_word(fd, 8) == n)
    assert(bench_read_word(fd, 16) == words)
{state_loads}
    assert(state[0] == 7 and state[1] == n)
    assert(state[2] == n * 16 and state[3] == n)
    assert(state[7] == 1 and state[8] == n * 16)
    assert(state[9] == (n + 1) * 16)
    assert(state[10] == 7 and state[15] == 8 and state[16] == 1)
    let mut i = 0
    while i < words {{
        buf_write(storage, i, bench_read_word(fd, {FIXTURE_HEADER_BYTES} + i * 8))
        i = i + 1
    }}
    assert(host_close(fd) == 0)
    return storage
}}
'''


def make_benchmark_source(base: str, n: int, mode: str) -> str:
    if mode not in MODES:
        raise ValueError(mode)
    hit_index = n - 1 if mode == "hit" else n
    expected_index = n - 1 if mode == "hit" else n
    expected_revision = n if mode == "hit" else n + 1
    expected_count = n if mode == "hit" else n + 1
    expected_used = expected_count * RECORD_BYTES
    expected_delta = 0 if mode == "hit" else RECORD_BYTES
    return base + key_helper() + fixture_loader_helper(n) + f'''
fn main() -> int {{
    let mut state: [int; INTERN_STATE_WORDS] = [0; INTERN_STATE_WORDS]
    let n = {n}
    let words = 2 * (n + 1)
    assert(host_arg_count() >= 2)
    let storage = bench_load(host_arg_at(1), &mut state, n, words)
    assert(state[1] == n and state[2] == n * 16 and state[3] == n)
    assert(state[9] == (n + 1) * 16 and state[16] == 1)
    let before_used = state[2]
    let before_capacity = state[9]
    let mut key: [u8; 8] = [u8(0); 8]
    bench_key({hit_index}, &mut key)
    let root = root_handle(&state).unwrap_or(fallback_handle())
    let start = clock_ns()
    let result = intern(storage, &mut state, &key, root)
    let elapsed = clock_ns() - start
    println(elapsed)
    println(result.error)
    println(result.id.index)
    println(state[1])
    println(state[3])
    println(state[2])
    println(state[2] - before_used)
    println(state[9])
    let next_storage = result.storage
    println(buf_len(next_storage))
    println(state[16])
    assert(elapsed >= 0)
    assert(result.error == 0)
    assert(result.id.owner_id == 7 and result.id.epoch == 1)
    assert(result.id.index == {expected_index})
    assert(state[1] == {expected_revision})
    assert(state[3] == {expected_count})
    assert(state[2] == {expected_used})
    assert(state[2] - before_used == {expected_delta})
    assert(state[9] == before_capacity)
    assert(buf_len(next_storage) == words)
    assert(state[16] == 1)
    assert(free_interner(next_storage, &mut state) == 0)
    return 0
}}
'''


def parse_setup_output(output: bytes, n: int) -> tuple[list[int], list[int]]:
    try:
        lines = output.decode("ascii").splitlines()
    except UnicodeDecodeError as error:
        raise RuntimeError("setup output was not ASCII") from error
    expected_words = 2 * (n + 1)
    if len(lines) != 20 + expected_words:
        raise RuntimeError(f"setup output has {len(lines)} lines; expected {20 + expected_words}")
    if lines[0] != "GOLDA_INTERNAL_FIXTURE_V1":
        raise RuntimeError(f"bad setup marker: {lines[:1]}")
    try:
        if int(lines[1]) != n or int(lines[2]) != expected_words:
            raise RuntimeError("setup header does not match requested N")
        state = [int(line) for line in lines[3:20]]
        words = [int(line) for line in lines[20:]]
    except ValueError as error:
        raise RuntimeError("setup output contains a non-integer") from error
    validate_fixture_contents(n, state, words)
    return state, words


def validate_fixture_contents(n: int, state: list[int], words: list[int]) -> None:
    expected_words = 2 * (n + 1)
    if len(state) != 17 or len(words) != expected_words:
        raise RuntimeError("fixture has the wrong state or storage length")
    expected_state = {
        0: 7,
        1: n,
        2: n * RECORD_BYTES,
        3: n,
        7: 1,
        8: n * RECORD_BYTES,
        9: (n + 1) * RECORD_BYTES,
        10: 7,
        15: 8,
        16: 1,
    }
    for index, value in expected_state.items():
        if state[index] != value:
            raise RuntimeError(f"fixture state[{index}]={state[index]}, expected {value}")
    packed = b"".join((word & MASK64).to_bytes(8, "little") for word in words)
    if packed[n * RECORD_BYTES :] != bytes(RECORD_BYTES):
        raise RuntimeError("fixture spare record is not zero")
    for index in range(n):
        record = packed[index * RECORD_BYTES : (index + 1) * RECORD_BYTES]
        if int.from_bytes(record[:HEADER_BYTES], "little") != KEY_BYTES:
            raise RuntimeError(f"fixture record {index} has the wrong length header")
        if record[HEADER_BYTES:] != key_bytes(index):
            raise RuntimeError(f"fixture record {index} has the wrong payload")


def fixture_payload(n: int, state: list[int], words: list[int]) -> bytes:
    header = struct.pack("<8sqq17q", FIXTURE_MAGIC, n, len(words), *state)
    if len(header) != FIXTURE_HEADER_BYTES:
        raise RuntimeError("internal fixture header size mismatch")
    return header + b"".join((word & MASK64).to_bytes(8, "little") for word in words)


def read_fixture(path: Path, n: int, fingerprint: str) -> tuple[list[int], list[int], dict]:
    sidecar_path = path.with_suffix(".json")
    try:
        sidecar = json.loads(sidecar_path.read_text())
        payload = path.read_bytes()
    except (OSError, ValueError) as error:
        raise RuntimeError(f"cannot read fixture cache {path}: {error}") from error
    if sidecar.get("schema") != FIXTURE_SCHEMA or sidecar.get("n") != n:
        raise RuntimeError(f"fixture cache identity mismatch: {path}")
    if sidecar.get("fingerprint") != fingerprint or sidecar.get("public_insert_replay") is not True:
        raise RuntimeError(f"fixture cache provenance mismatch: {path}")
    if sidecar.get("setup_tier") != "O2":
        raise RuntimeError(f"fixture cache was not public-replayed at O2: {path}")
    if hashlib.sha256(payload).hexdigest() != sidecar.get("sha256"):
        raise RuntimeError(f"fixture cache checksum mismatch: {path}")
    expected_length = FIXTURE_HEADER_BYTES + 2 * (n + 1) * 8
    if len(payload) != expected_length:
        raise RuntimeError(f"fixture cache length mismatch: {path}")
    try:
        magic, cached_n, cached_words, *state = struct.unpack_from("<8sqq17q", payload)
        words = [
            value[0]
            for value in struct.iter_unpack("<Q", payload[FIXTURE_HEADER_BYTES:])
        ]
    except struct.error as error:
        raise RuntimeError(f"fixture cache is truncated: {path}") from error
    signed_words = [value if value < (1 << 63) else value - (1 << 64) for value in words]
    if magic != FIXTURE_MAGIC or cached_n != n or cached_words != 2 * (n + 1):
        raise RuntimeError(f"fixture cache header mismatch: {path}")
    validate_fixture_contents(n, state, signed_words)
    return state, signed_words, sidecar


def ensure_fixture(
    fixture_dir: Path,
    golda: str,
    base: str,
    n: int,
    build_work: Path,
    fingerprint: str,
    setup_timeout: float,
) -> tuple[Path, dict]:
    fixture_dir.mkdir(parents=True, exist_ok=True)
    path = fixture_dir / f"interner-n{n}-public.bin"
    sidecar_path = path.with_suffix(".json")
    if path.exists() and sidecar_path.exists():
        try:
            _, _, sidecar = read_fixture(path, n, fingerprint)
            return path, sidecar
        except RuntimeError as error:
            print(f"fixture cache invalid ({error}); regenerating N={n}", flush=True)

    print(f"public insertion replay for N={n} (O2 setup; may be quadratic)", flush=True)
    executable = build_program(
        golda,
        make_setup_source(base, n),
        "O2",
        build_work,
        f"setup-n{n}",
    )
    started = time.perf_counter_ns()
    try:
        result = subprocess.run(
            [str(executable)], cwd=ROOT, capture_output=True, timeout=setup_timeout
        )
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"public insertion setup timed out for N={n}") from error
    wall_ns = time.perf_counter_ns() - started
    if result.returncode or result.stderr:
        raise RuntimeError(
            f"public insertion setup failed for N={n}: rc={result.returncode}, "
            f"stdout={result.stdout[-1000:]!r}, stderr={result.stderr[-1000:]!r}"
        )
    state, words = parse_setup_output(result.stdout, n)
    payload = fixture_payload(n, state, words)
    temporary = path.with_suffix(".tmp")
    temporary.write_bytes(payload)
    temporary.replace(path)
    sidecar = {
        "schema": FIXTURE_SCHEMA,
        "n": n,
        "fingerprint": fingerprint,
        "public_insert_replay": True,
        "setup_tier": "O2",
        "state": state,
        "word_count": len(words),
        "sha256": hashlib.sha256(payload).hexdigest(),
        "setup_wall_ns": wall_ns,
        "head_at_fixture_generation": git_head(),
    }
    temporary_sidecar = sidecar_path.with_suffix(".tmp")
    temporary_sidecar.write_text(json.dumps(sidecar, indent=2) + "\n")
    temporary_sidecar.replace(sidecar_path)
    return path, sidecar


def run_benchmark(
    executable: Path,
    fixture: Path,
    n: int,
    mode: str,
    timeout: float,
    counted: bool,
) -> dict:
    started = time.perf_counter_ns()
    try:
        result = subprocess.run(
            [str(executable), str(fixture)], cwd=ROOT, capture_output=True, timeout=timeout
        )
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"benchmark timed out for {executable}") from error
    wall_ns = time.perf_counter_ns() - started
    if result.returncode:
        raise RuntimeError(
            f"benchmark failed for {executable}: rc={result.returncode}, "
            f"stdout={result.stdout[-1000:]!r}, stderr={result.stderr[-1000:]!r}"
        )
    try:
        lines = result.stdout.decode("ascii").splitlines()
        values = [int(line) for line in lines]
    except (UnicodeDecodeError, ValueError) as error:
        raise RuntimeError(f"bad benchmark output for {executable}: {result.stdout!r}") from error
    if len(values) != 10:
        raise RuntimeError(f"expected 10 output lines for {executable}, got {len(values)}")
    expected_index = n - 1 if mode == "hit" else n
    expected_revision = n if mode == "hit" else n + 1
    expected_count = n if mode == "hit" else n + 1
    expected_used = expected_count * RECORD_BYTES
    expected_delta = 0 if mode == "hit" else RECORD_BYTES
    expected_tail = [
        0,
        expected_index,
        expected_revision,
        expected_count,
        expected_used,
        expected_delta,
        (n + 1) * RECORD_BYTES,
        2 * (n + 1),
        1,
    ]
    if values[0] < 0 or values[1:] != expected_tail:
        raise RuntimeError(
            f"public result/capacity mismatch for {executable}: {values}; expected tail {expected_tail}"
        )
    expected_writes = 0 if mode == "hit" else RECORD_BYTES
    if counted:
        if result.stderr != WRITE_MARKER * expected_writes:
            raise RuntimeError(
                f"write marker mismatch for {executable}: got {len(result.stderr)} bytes, "
                f"expected {expected_writes}"
            )
    elif result.stderr:
        raise RuntimeError(f"unexpected stderr from pristine benchmark {executable}: {result.stderr!r}")
    write_calls = len(result.stderr) if counted else 0
    return {
        "elapsed_ns": values[0],
        "wall_ns": wall_ns,
        "write_calls": write_calls,
        "write_bytes": write_calls * 8,
        "bytes_per_write": (8 if write_calls else None),
        "packed_bytes_appended": values[6],
        "observed": {
            "error": values[1],
            "id_index": values[2],
            "revision_after": values[3],
            "count_after": values[4],
            "used_bytes_after": values[5],
            "capacity_after": values[7],
            "owned_words_after": values[8],
            "epoch_after": values[9],
        },
    }


def us(value_ns: int | float) -> str:
    return f"{value_ns / 1000:.3f}"


def cell_summary(cell: dict) -> str:
    samples = cell["samples_ns"]
    return f"{us(statistics.median(samples))} [{us(min(samples))}–{us(max(samples))}]"


def markdown_report(report: dict) -> str:
    lines = [
        "# Interner packed-scan measurement",
        "",
        "Measurement-only evidence for slice 8; this does not implement or change "
        "the interner, its public API, or its metadata layout.",
        "",
        f"measurement head: `{report['head']}`",
        "",
        "Workload: deterministic 8-byte binary keys; hit is the last existing key, "
        "miss is a distinct absent key. Each record is an 8-byte little-endian length "
        "plus an 8-byte payload (16 bytes/record). Fixtures are created by N public "
        "`intern` insertions at O2, serialized, and validated byte-for-byte. Benchmark "
        "processes load them outside the timed region. `init_with_capacity` reserves "
        "room for N+1 records so miss does not grow.",
        "",
        "Timing is one public `intern` call bracketed by `clock_ns()`; setup/loading, "
        "printing, assertions, and free are excluded. Each cell has three consecutive "
        "process runs. Cells show median [minimum–maximum] in microseconds.",
        "",
        "Packed write accounting comes from a separate temporary builder copy which "
        "emits a marker after each existing packed `buf_write` in `r2_builder_append_word`. "
        "Each marker is one 8-byte OwnedBuf word write. `packed bytes appended` is the "
        "public metadata delta; `bytes/write` is measured packed word bytes divided by "
        "measured write calls (n/a for a zero-write hit). Metadata and marker-channel "
        "writes are not included.",
        "",
        "## Capacity ladder",
        "",
        "| N | measured bytes/record | used bytes at N | init_with_capacity bytes | OwnedBuf words | spare record bytes |",
        "| ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for row in report["capacity"]:
        lines.append(
            f"| {row['n']} | {row['bytes_per_record']} | {row['used_bytes']} | "
            f"{row['init_with_capacity_bytes']} | {row['owned_words']} | "
            f"{row['spare_record_bytes']} |"
        )
    lines += [
        "",
        "## M1 scan and packed-write cost",
        "",
        "| N | tier | operation | median [range] µs | packed bytes appended | packed write calls | bytes/write |",
        "| ---: | --- | --- | ---: | ---: | ---: | ---: |",
    ]
    for cell in report["cells"]:
        writes = cell["write_calls_samples"]
        write_calls = statistics.median(writes)
        bytes_per_write = cell["bytes_per_write_samples"][0]
        write_text = "n/a" if bytes_per_write is None else str(bytes_per_write)
        lines.append(
            f"| {cell['n']} | {cell['tier']} | {cell['mode']} | {cell_summary(cell)} | "
            f"{statistics.median(cell['packed_bytes_appended_samples'])} | "
            f"{write_calls:g} | {write_text} |"
        )
    lines += [
        "",
        "The miss includes the absent-key scan and append. The generated programs pin "
        "the resulting index, revision, count, used bytes, epoch, capacity, and owned "
        "word count. A hit does not bump the interner revision. Raw nanosecond and "
        "write samples are in the JSON report.",
        "",
    ]
    return "\n".join(lines)


def parse_ns(value: str | None) -> tuple[int, ...]:
    if value is None:
        return NS
    try:
        values = tuple(int(item.strip()) for item in value.split(",") if item.strip())
    except ValueError as error:
        raise argparse.ArgumentTypeError("N values must be comma-separated integers") from error
    if not values or any(n <= 0 for n in values):
        raise argparse.ArgumentTypeError("N values must be positive")
    return values


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--golda", default=os.environ.get("GOLDA", str(ROOT / "target/debug/golda"))
    )
    parser.add_argument("--json", dest="json_path")
    parser.add_argument("--markdown", dest="markdown_path")
    parser.add_argument("--n", type=parse_ns, help="comma-separated N values (default: 1000,4000,16000,64000)")
    parser.add_argument("--fixture-dir", help="retain and reuse validated public-replay fixtures")
    parser.add_argument("--timeout", type=float, default=300.0, help="per-benchmark-process timeout in seconds")
    parser.add_argument("--setup-timeout", type=float, default=3600.0, help="per-N public-replay timeout in seconds")
    args = parser.parse_args()
    golda = str(Path(args.golda).resolve())
    if not Path(golda).is_file():
        raise SystemExit(f"Golda compiler not found: {golda}")
    if args.timeout <= 0 or args.setup_timeout <= 0:
        raise SystemExit("timeouts must be positive")
    ns = args.n or NS
    keys = [key_bytes(i) for i in range(max(ns) + 1)]
    if len(set(keys)) != len(keys):
        raise RuntimeError("benchmark key generator produced a duplicate")

    base = interner_base()
    fingerprint = source_fingerprint()
    report = {
        "schema": "golda.interner-scan-bench.v2",
        "head": git_head(),
        "compiler": golda,
        "runs_per_cell": RUNS,
        "fixture_schema": FIXTURE_SCHEMA,
        "fixture_fingerprint": fingerprint,
        "workload": {
            "key_bytes": KEY_BYTES,
            "header_bytes": HEADER_BYTES,
            "record_bytes": RECORD_BYTES,
            "hit": "last existing key (index N-1)",
            "miss": "distinct absent key (index N)",
            "timer": "clock_ns around one public intern call",
            "setup": "N public intern insertions at O2, serialized and validated",
            "write_instrumentation": "temporary byte_builder marker after packed buf_write",
        },
        "cells": [],
        "capacity": [],
    }
    with tempfile.TemporaryDirectory(prefix="golda-interner-scan-") as temporary:
        temporary_path = Path(temporary)
        build_work = temporary_path / "build"
        fixture_dir = (
            Path(args.fixture_dir).resolve()
            if args.fixture_dir
            else temporary_path / "fixtures"
        )
        fixture_dir.mkdir(parents=True, exist_ok=True)
        for n in ns:
            fixture, sidecar = ensure_fixture(
                fixture_dir, golda, base, n, build_work, fingerprint, args.setup_timeout
            )
            state = sidecar["state"]
            report["capacity"].append(
                {
                    "n": n,
                    "bytes_per_record": state[2] // state[3],
                    "used_bytes": state[2],
                    "init_with_capacity_bytes": state[9],
                    "owned_words": sidecar["word_count"],
                    "spare_record_bytes": state[9] - state[2],
                    "fixture": str(fixture),
                    "fixture_sha256": sidecar["sha256"],
                    "fixture_setup_wall_ns": sidecar.get("setup_wall_ns"),
                }
            )
            for tier in TIERS:
                for mode in MODES:
                    name = f"n{n}_{mode}_{tier}"
                    source_text = make_benchmark_source(base, n, mode)
                    pristine = build_program(
                        golda, source_text, tier, build_work, name + "-pristine"
                    )
                    counted = build_program(
                        golda,
                        source_text,
                        tier,
                        build_work,
                        name + "-counted",
                        instrument_writes=True,
                    )
                    timing_samples = []
                    wall_samples = []
                    write_samples = []
                    write_bytes_samples = []
                    bytes_per_write_samples = []
                    packed_samples = []
                    observed = None
                    # Keep the three timing runs consecutive and pristine.  The
                    # separate counted runs follow them and never perturb them.
                    for _ in range(RUNS):
                        sample = run_benchmark(pristine, fixture, n, mode, args.timeout, False)
                        timing_samples.append(sample["elapsed_ns"])
                        wall_samples.append(sample["wall_ns"])
                        packed_samples.append(sample["packed_bytes_appended"])
                        if observed is None:
                            observed = sample["observed"]
                        elif sample["observed"] != observed:
                            raise RuntimeError(f"non-deterministic result metadata for {name}")
                    for _ in range(RUNS):
                        sample = run_benchmark(counted, fixture, n, mode, args.timeout, True)
                        write_samples.append(sample["write_calls"])
                        write_bytes_samples.append(sample["write_bytes"])
                        bytes_per_write_samples.append(sample["bytes_per_write"])
                        if sample["packed_bytes_appended"] != packed_samples[0]:
                            raise RuntimeError(f"counted/timing append mismatch for {name}")
                    cell = {
                        "n": n,
                        "mode": mode,
                        "tier": tier,
                        "samples_ns": timing_samples,
                        "wall_samples_ns": wall_samples,
                        "median_ns": statistics.median(timing_samples),
                        "min_ns": min(timing_samples),
                        "max_ns": max(timing_samples),
                        "median_ns_per_record": statistics.median(timing_samples) / n,
                        "write_calls_samples": write_samples,
                        "write_bytes_samples": write_bytes_samples,
                        "bytes_per_write_samples": bytes_per_write_samples,
                        "packed_bytes_appended_samples": packed_samples,
                        "observed": observed,
                    }
                    report["cells"].append(cell)
                    print(
                        f"n={n} tier={tier} mode={mode} "
                        f"median_us={us(cell['median_ns'])} "
                        f"range_us=[{us(cell['min_ns'])},{us(cell['max_ns'])}] "
                        f"writes={write_samples[0]} bytes/write={bytes_per_write_samples[0]}",
                        flush=True,
                    )

    rendered = markdown_report(report)
    if args.json_path:
        output = Path(args.json_path)
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(report, indent=2) + "\n")
    if args.markdown_path:
        output = Path(args.markdown_path)
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(rendered)
    if not args.json_path and not args.markdown_path:
        print(rendered)


if __name__ == "__main__":
    main()
