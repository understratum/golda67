#!/usr/bin/env python3
"""P1 schema coverage: ALL variants vs. covered by an explicit schema.

Reads `StdFn::ALL` (src/intrinsic_contracts.rs, cfg(test)) and the family list
`STR_SLICE_ARRAY_FAMILIES`, then counts per family how many ALL instances exist.
The schema decisions per family (x86 native / cross lowered / explicit E0902) are
produced by the Rust tests in tests/str_slice_array_schema_tests.rs; this script
reports counts and checks membership consistency. Run from the repo root.
"""
import re, sys, pathlib

src = pathlib.Path("src/intrinsic_contracts.rs").read_text()

def block(start_pat: str, end_pat: str) -> str:
    i = src.index(start_pat)
    j = src.index(end_pat, i)
    return src[i:j]

all_body = block("pub(crate) const ALL: &[StdFn] = &[", "];")
fam_body = block("pub(crate) const STR_SLICE_ARRAY_FAMILIES: &[&str] = &[", "];")
sret_body = block("pub(crate) const SRET_REF_FAMILIES: &[&str] = &[", "];")
fat_body = block("pub(crate) const FAT_PTR_FAMILIES: &[&str] = &[", "];")
float_body = block("pub(crate) const FLOAT_FAMILIES: &[&str] = &[", "];")
buf_mapped_body = block("pub(crate) const BUF_MAPPED_FAMILIES: &[&str] = &[", "];")
host_scalar_body = block("pub(crate) const HOST_SCALAR_FAMILIES: &[&str] = &[", "];")
host_non_scalar_body = block("pub(crate) const HOST_NON_SCALAR_FAMILIES: &[&str] = &[", "];")

all_variants = [m.group(0) for m in re.finditer(r"StdFn::\w+(?:\s*\{[^}]*\})?", all_body)]
all_variants = [v.replace("StdFn::", "") for v in all_variants]
families = re.findall(r'"(\w+)"', fam_body)
sret_families = re.findall(r'"(\w+)"', sret_body)
fat_families = re.findall(r'"(\w+)"', fat_body)
float_families = re.findall(r'"(\w+)"', float_body)
buf_mapped_families = re.findall(r'"(\w+)"', buf_mapped_body)
host_scalar_families = re.findall(r'"(\w+)"', host_scalar_body)
host_non_scalar_families = re.findall(r'"(\w+)"', host_non_scalar_body)
families_all = families + sret_families + fat_families + float_families + buf_mapped_families + host_scalar_families + host_non_scalar_families

def family_of(v: str) -> str:
    m = re.match(r"\w+", v)
    return m.group(0)

rows = []
total_all = len(all_variants)
group_all = 0
for fam in families_all:
    n = sum(1 for v in all_variants if family_of(v) == fam)
    group_all += n
    rows.append((fam, n))

missing = [f for f, n in rows if n == 0]
scalar_body = block("pub(crate) const SCALAR_GROUP: &[StdFn] = &[", "];")
scalar_names = re.findall(r"StdFn::(\w+)", scalar_body)
scalar_all = sum(1 for v in all_variants if family_of(v) in scalar_names)
print(f"ALL variants total: {total_all}")
print(f"scalar group members: {len(scalar_names)} (ALL instances: {scalar_all})")
print(f"schema-covered ALL instances (all schema families): {scalar_all + group_all} of {total_all}")
print(f"string/slice/array families listed: {len(families)}; Sret/Ref families listed: {len(sret_families)}")
print(f"ALL instances in those families: {group_all}")
print(f"families with no ALL instance: {missing or 'none'}")
print()
print("| family | ALL instances | schema |")
print("|---|---|---|")
for fam, n in rows:
    print(f"| {fam} | {n} | {'yes' if n else 'MISSING'} |")
