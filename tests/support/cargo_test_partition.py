#!/usr/bin/env python3
"""Generate and verify the permanent Cargo test partition and RC ledger.

The target inventory is the direct ``tests/*.rs`` glob.  In particular,
``git ls-files 'tests/*.rs'`` is not equivalent: that pathspec also selects
``tests/support/*.rs``.  The historical A1 gate supplies chunk membership
only; every membership decision is recomputed from the files present when
this script runs.

Usage:
  python3 tests/support/cargo_test_partition.py --write
  python3 tests/support/cargo_test_partition.py --check
  python3 tests/support/cargo_test_partition.py --args focused
  python3 tests/support/cargo_test_partition.py --check-rc rcchunks

``--check-rc`` is the final CI ledger check.  Every test job must upload one
``rcchunk-<chunk>/RCchunk`` artifact containing its chunk name and numeric RC;
missing artifacts, unexpected chunks, stale manifests, and nonzero RCs all
fail closed.
"""
import argparse
import difflib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / ".github/cargo-test-partition.json"
WORKFLOW = ROOT / ".github/workflows/cargo-tests.yml"
DEFAULT_NEW_CHUNK = "full-c2-rest-a"
FOCUSED = [
    "buf_mapped_schema_tests",
    "buf_mapped_lifetime_tests",
    "parallel_marker_protocol_tests",
]
TEST_CHUNK_ORDER = [
    "focused", "compiler", "full-c1", "full-c2-rest-a", "full-c2-rest-b1",
    "full-c2-rest-b2", "full-c2-isolated", "full-c3", "full-c4",
]
COMMAND_CHUNKS = {
    "full-bins-examples": ["--bins", "--examples"],
    "full-doc": ["--doc"],
}
BASE_JOBS = ("lib", "focused", "compiler")
# Membership template from the historical A1 gate (a6d86c4).  It is not a
# substitute for the implementation-time inventory below.
HISTORICAL = {
    "full-c1": """
        aarch64_lea_subset_tests aggregate_effect_order_tests allocator_policy_tests
        allocator_runtime_tests argkind_hardening_tests artifact_runtime_tests
        cfg_block_merge_tests cfg_branch_temp_tests cfg_load_hoist_tests
        clock_runtime_tests closed_form_tests declaration_runtime_tests
        density_capsule_tests dependent_type_tests descriptor_byte_tests
        directory_runtime_tests dns_tests egraph_tests environment_runtime_tests
        expr_capsule_tests fat_ptr_schema_tests float_schema_tests fp_boundary_tests
        fp_contract_tests fp_oracle_tests full_array_reduction_tests futex_v1_verify
        futex_v2_verify futex_v3_progress_policy futex_v3_source_api generic_cache_tests
        gvn_scalar_tests heap_std_tests host_bulk_tests host_runtime_tests
    """.split(),
    "full-c2-rest-a": """
        evaluator_semantics_tests len_rematerialization_tests hosts_resolution_tests
        indirect_byte_mask_tests indirect_loan_tests inline_expansion_tests
        input_budget_tests int_cast_bitint_tests interprocedural_byte_contract_tests
        interprocedural_owner_field_tests ip_address_parse_tests kernighan_popcnt_tests
        lazy_scalar_tests lea_identity_property_tests lea_identity_tests lexer_tests
        licm_facility_tests lifetime_tests linear_struct_field_tests
    """.split(),
    "full-c2-rest-b1": """
        linux_alloc_time_stage10_tests linux_cwd_uname_tests linux_epoll_timerfd_tests
        linux_fd_io_tests linux_file_stage4_tests linux_getrandom_tests
        linux_identity_tests linux_inotify_stage8_tests linux_inventory_tests
    """.split(),
    "full-c2-rest-b2": """
        linux_ipv6_tests linux_links_tests linux_multicast_tests
        linux_network_stage7_tests linux_paths_meta_tests linux_process_stage5_tests
        linux_safe_wrapper_tests linux_signal_wait_sched_tests a6_frontend_lowering_tests
    """.split(),
    "full-c2-isolated": ["linux_process_time_stage14_tests"],
    "full-c3": """
        linux_socket_address_tests linux_socket_nonblocking_tests
        linux_specialized_stage8_tests linux_sysinfo_sched_tests linux_time_stage6_tests
        linux_udp_addressed_tests linux_vector_io_stage13_tests linux_xattr_msg_tests
        linux_xattr_stage8_tests loop_stack_cleanup_tests magic_division_property_tests
        magic_triple_verifier_tests memory_effect_tests memory_oracle_tests
        metadata_runtime_tests optimizer_differential_tests oracle_vm_tests p4_verify_tests
        p5_incremental_corpus_tests p6_corpus_differential_tests
        p6_observation_expansion_tests p6_oracle_coverage_tests p6_prepared_reuse_tests
        p7_integration_tests p7_witness_expansion_tests p7_witness_tests
        p9_page_mapping_elf_tests packed_init_tests page_mapping_runtime_tests
        phase3_budget_tests physical_abi_contract_tests process_runtime_tests
        project_diagnostic_runtime_tests project_driver_runtime_tests
        project_heap_runtime_tests
    """.split(),
    "full-c4": """
        p5_unwind_state_tests backend_evaluation_order_tests project_loader_runtime_tests
        project_source_map_tests publication_runtime_tests r19_r20_frontend_tests
        random_io_runtime_tests range_contract_tests recoverable_allocator_tests
        region_ticket_provenance_tests revision_tests riscv64_lea_subset_tests safety_tests
        scheduler_runtime_regression_tests shared_reference_tests simd_contract_tests
        single_use_forward_tests slice_call_alias_tests source_io_runtime_tests
        sret_ref_schema_tests std_os_linux_tests storage_contract_tests
        str_slice_array_schema_tests typed_ids_tests typed_sret_contract_tests
        verifier_mutation_p1_tests windows_context_tests windows_directory_tests
        windows_file_tests windows_memory_tests windows_metadata_tests windows_path_tests
        windows_process_tests zz_stage14_debug
    """.split(),
}


def actual_targets():
    """Return direct integration-test stems, excluding tests/support/*.rs."""
    result = []
    for path in sorted((ROOT / "tests").glob("*.rs"), key=lambda p: p.name):
        if not re.fullmatch(r"[A-Za-z0-9_]+", path.stem):
            raise ValueError(f"unsafe cargo test target name: {path}")
        result.append(path.stem)
    if len(result) != len(set(result)):
        raise ValueError("duplicate direct test target names")
    return result


def full_chunk_names(partition):
    return [name for name in TEST_CHUNK_ORDER if name not in ("focused", "compiler")] + list(
        partition["command_chunks"]
    )


def build_partition():
    actual = set(actual_targets())
    chunks = {name: [] for name in TEST_CHUNK_ORDER}
    chunks["focused"] = [name for name in FOCUSED if name in actual]
    # This is intentionally conditional on the implementation-time tree.  A1
    # is not assumed to be merged merely because an old gate named it.
    if "host_scalar_schema_tests" in actual:
        chunks["focused"].append("host_scalar_schema_tests")
    chunks["compiler"] = ["compiler_tests"] if "compiler_tests" in actual else []
    assigned = {name for values in chunks.values() for name in values}

    for chunk, names in HISTORICAL.items():
        for name in names:
            if name not in actual:
                continue
            if name in assigned:
                raise ValueError(f"historical target occurs in multiple chunks: {name}")
            chunks[chunk].append(name)
            assigned.add(name)

    # New integration tests are not silently dropped.  Keep the historical
    # b1/b2 chunks unchanged and place previously unpartitioned targets in a
    # reasonably sized existing chunk; focused T1 coverage stays focused.
    for name in sorted(actual - assigned):
        chunks[DEFAULT_NEW_CHUNK].append(name)
        assigned.add(name)

    for values in chunks.values():
        values.sort()
    flat = [name for values in chunks.values() for name in values]
    if len(flat) != len(set(flat)):
        raise ValueError("a tests/*.rs target occurs in more than one chunk")
    if set(flat) != actual:
        raise ValueError(
            f"partition mismatch: missing={sorted(actual - set(flat))}, "
            f"extra={sorted(set(flat) - actual)}"
        )
    return {
        "version": 1,
        "source_glob": "tests/*.rs",
        "test_chunks": chunks,
        "command_chunks": COMMAND_CHUNKS,
    }


def serialized(partition):
    return json.dumps(partition, indent=2, sort_keys=True) + "\n"


def read_manifest():
    return MANIFEST.read_text(encoding="utf-8")


def check_manifest(partition):
    expected = serialized(partition)
    try:
        current = read_manifest()
    except FileNotFoundError:
        current = ""
    if current != expected:
        print("partition manifest is stale; run --write", file=sys.stderr)
        print("".join(difflib.unified_diff(
            current.splitlines(True), expected.splitlines(True),
            fromfile="committed", tofile="implementation-time",
        )), file=sys.stderr)
        raise ValueError("partition manifest does not match the actual tests/*.rs inventory")


def job_block(text, name):
    match = re.search(
        rf"(?ms)^  {re.escape(name)}:\n(.*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text
    )
    if not match:
        raise ValueError(f"workflow job is missing: {name}")
    return match.group(1)


def check_workflow(partition):
    text = WORKFLOW.read_text(encoding="utf-8")
    for forbidden in ("continue-on-error", "set +e"):
        if forbidden in text:
            raise ValueError(f"workflow contains forbidden masking pattern: {forbidden}")
    matrix_block = re.search(r"(?ms)^\s+chunk:\n(.*?)^\s+steps:", text)
    if not matrix_block:
        raise ValueError("full-chunks matrix block is missing")
    matrix = set(re.findall(r"(?m)^\s+-\s+(full-[A-Za-z0-9_-]+)\s*$", matrix_block.group(1)))
    expected = set(full_chunk_names(partition))
    if matrix != expected:
        raise ValueError(f"matrix mismatch: expected={sorted(expected)}, actual={sorted(matrix)}")
    for job in BASE_JOBS:
        block = job_block(text, job)
        if "timeout-minutes: 20" not in block:
            raise ValueError(f"{job} must have literal timeout-minutes: 20")
        if "rcchunk-" not in block or "RCchunk" not in block:
            raise ValueError(f"{job} must upload its RCchunk artifact")
    full = job_block(text, "full-chunks")
    if "timeout-minutes: 45" not in full:
        raise ValueError("full-chunks must have literal timeout-minutes: 45")
    if "rcchunk-${{ matrix.chunk }}" not in full or "RCchunk" not in full:
        raise ValueError("full-chunks must upload one RCchunk artifact per matrix leg")
    for job in ("focused", "compiler"):
        if f"--args {job}" not in job_block(text, job):
            raise ValueError(f"{job} must resolve its targets from the manifest")
    if "--args \"${{ matrix.chunk }}\"" not in full:
        raise ValueError("full-chunks must resolve each matrix leg from the manifest")
    partition_job = job_block(text, "partition-check")
    if "cargo_test_partition.py --check" not in partition_job:
        raise ValueError("partition-check must run the fail-closed inventory check")
    rc_job = job_block(text, "rc-chunks")
    if "if: always()" not in rc_job or "cargo_test_partition.py --check-rc" not in rc_job:
        raise ValueError("rc-chunks must run always and validate the RC ledger")
    for dependency in ("partition-check", *BASE_JOBS, "full-chunks"):
        if not re.search(rf"(?m)^\s*-?\s*{re.escape(dependency)}\s*(?:,|\]|$)", rc_job):
            raise ValueError(f"rc-chunks does not depend on {dependency}")


def args_for_chunk(partition, chunk):
    if chunk in partition["command_chunks"]:
        return " ".join(partition["command_chunks"][chunk])
    tests = partition["test_chunks"].get(chunk)
    if tests is None:
        raise ValueError(f"unknown Cargo chunk: {chunk}")
    if not tests:
        raise ValueError(f"refusing to run an empty Cargo chunk: {chunk}")
    return " ".join(f"--test {name}" for name in tests)


def check_rc(directory, partition):
    root = Path(directory)
    expected_chunks = [*BASE_JOBS, *full_chunk_names(partition)]
    expected_dirs = {f"rcchunk-{chunk}" for chunk in expected_chunks}
    actual_dirs = {
        path.name for path in root.glob("rcchunk-*") if path.is_dir()
    } if root.is_dir() else set()
    errors = []
    for missing in sorted(expected_dirs - actual_dirs):
        errors.append(f"missing RCchunk artifact directory: {missing}")
    for unexpected in sorted(actual_dirs - expected_dirs):
        errors.append(f"unexpected RCchunk artifact directory: {unexpected}")
    for chunk in expected_chunks:
        path = root / f"rcchunk-{chunk}" / "RCchunk"
        if not path.is_file():
            if f"rcchunk-{chunk}" in actual_dirs:
                errors.append(f"missing RCchunk file for {chunk}")
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        if len(lines) != 2 or lines[0] != f"chunk={chunk}" or not re.fullmatch(
            r"rc=(0|[1-9][0-9]*)", lines[1]
        ):
            errors.append(f"malformed RCchunk for {chunk}: {lines!r}")
        elif lines[1] != "rc=0":
            errors.append(f"nonzero RC for {chunk}: {lines[1]}")
    if errors:
        raise ValueError("; ".join(errors))
    print(f"RC ledger OK: {len(expected_chunks)} chunks, all artifacts present and RC=0")


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--args", metavar="CHUNK")
    mode.add_argument("--check-rc", metavar="DIR")
    args = parser.parse_args()
    try:
        partition = build_partition()
        if args.write:
            MANIFEST.write_text(serialized(partition), encoding="utf-8")
            print(f"wrote {MANIFEST.relative_to(ROOT)}: "
                  f"{sum(len(v) for v in partition['test_chunks'].values())} test targets")
            return
        if args.args is not None:
            # Do not silently generate a different test set from a stale
            # committed manifest; the workflow's partition-check is the
            # authority, and this mode fails closed as well.
            if json.loads(read_manifest()) != partition:
                raise ValueError("cannot resolve args from a stale partition manifest")
            print(args_for_chunk(partition, args.args))
            return
        check_manifest(partition)
        check_workflow(partition)
        if args.check_rc is not None:
            check_rc(args.check_rc, partition)
            return
        print(f"partition check OK: {len(actual_targets())} direct tests, exactly one chunk each")
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as error:
        print(f"partition check failed: {error}", file=sys.stderr)
        raise SystemExit(1)


if __name__ == "__main__":
    main()
