# P1 phase 5: Sret/Ref group schemas

Group members (`StdFn`): `SretBorrow`, `SretStore { field }`, `SharedBorrow`,
`SharedRead { kind: Int | Bool | Float }`. Family list: `SRET_REF_FAMILIES` in
`src/intrinsic_contracts.rs`. Schema: `StdFn::group_schema` (fail-closed: `None` outside the group).

## Schema table

| Member | Arity | Operands | Result | Writes op0 | Pure | x86-64 native | Cross (AArch64/RISC-V) |
|---|---|---|---|---|---|---|---|
| SretBorrow | 1 | Any | Sret | no | yes | yes | lowered (`codegen_aarch64.rs` / `codegen_riscv64.rs` arms) |
| SretStore { field } | 2 | Sret, Any | Void | **yes** (nominal target) | no | yes | lowered (same arms) |
| SharedBorrow | 1 | Any | Ref | no | yes | yes | **explicit E0902** (no arm) |
| SharedRead { kind } | 1 | Ref | Int / Bool / Float | no | yes | yes | **explicit E0902** (no arm) |

Result of `SharedRead` follows `kind`. `group_schema` agrees with `sir_arity` and `signature()`
(`group_schema_agrees_with_arity_and_signature`).

## Tests

`tests/sret_ref_schema_tests.rs`:
- `wrong_arity_is_rejected_for_every_member`: E0901 "arity" for 0 and n+1 args (all six instances).
- `sret_store_rejects_non_sret_target`: E0901 for Int and Bool as the SretStore target.
- `shared_read_rejects_non_reference_operand`: E0901 for Int and Bool, for each kind.
- `shared_borrow_then_read_verifies_for_each_kind`: well-typed borrow then read verifies (Int, Bool, Float).
- `ref_pair_is_explicit_e0902_on_cross_targets`: SharedBorrow/SharedRead on AArch64 and RISC-V give
  a named E0902 "is not implemented".
- `sret_pair_passes_the_member_gate_on_cross_targets`: SretBorrow/SretStore do not get the named
  member E0902 (a whole-function page-ABI gate can still apply; that is reported separately).
- `group_members_execute_on_x86_64`: four source programs at O0/O2/O3 with exit codes
  (struct field write 13; `&int` read 5; `&bool` read 1; `&float` read 1).

Unit tests in `src/intrinsic_contracts.rs`: the family-membership test now covers both lists;
the writes-operand-0 test includes `SretStore`.

## Coverage

`python3 benchmarks/p1_schema_coverage.py`: 69 of 385 `ALL` instances have a schema
(16 scalar + 29 string/slice/array + 6 Sret/Ref + 3 Fat + 15 Float). The Sret/Ref families contribute 6 instances;
the Fat family (`FatPtrRawPtr`, `FatPtrRawLen`, `FatPtrMake`) contributes 3.

Covered before the Fat slice (main `d8d3767`, recounted before start): **51 of 385**.
Covered after the Fat slice: **54 of 385**.
Covered before the Float slice: **54 of 385**. Covered after the Float slice: **69 of 385**.

Float slice: `Fsqrt`, `RsqrtFast`, `Fabs`, `Ffloor`, `Fceil`, `Ftrunc`, `Fround` (`Exact(1)`, `[Float] -> Float`);
`Fmin`, `Fmax`, `Copysign` (`Exact(2)`, `[Float, Float] -> Float`); `Fma` (`Exact(3)`, three Float);
`FloatToBits`, `FloatToInt` (`Exact(1)`, `[Float] -> Int`); `BitsToFloat`, `IntToFloat` (`Exact(1)`, `[Int] -> Float`).
Cross-target: false for all 15 (none is in `page_sir_supported`); AArch64/RISC-V reject them by name.
x86-native: the table marks only the array members false, so `x86_native = true` for all 15. `Fma` is
still rejected on x86-64, through the pre-existing `x86_runtime_supported` path (E0902 "runtime intrinsic
Fma is not implemented"), unchanged.

Fat slice: `FatPtrRawPtr`/`FatPtrRawLen` = `Exact(1)`, `[FatPtr] -> Int`; `FatPtrMake` = `Exact(2)`,
`[Int, Int] -> Fat`. Operand kinds and result equal `signature()`. x86-native; not cross-target (absent from `page_sir_supported`, so AArch64/RISC-V reject them with a named E0902).
No verifier logic changed; tests in `tests/fat_ptr_schema_tests.rs`.

Correction (P1 Fat contract, after #210): #210 set `cross_target = true` for the Fat members,
based on codegen arms found by grep. The verifier's `page_sir_supported` list (sir_verify.rs,
`verify_target`, non-x86 branch) does not admit `FatPtr*`, so AArch64/RISC-V rejected them with
E0902 "unsupported SIR expression" before and after #210. The corrected schema sets
`cross_target = false`; the member gate now reports the same E0902 by name. Verdict unchanged.
The `cross_target_members_are_exactly_the_lowered_ones` expectation is back to the four original members.

## Known gaps (stated plainly)

- `SretBorrow` and `SharedBorrow` take `ArgKind::Any`. The schema does not require a nominal
  aggregate (SretBorrow) or a scalar (SharedBorrow). The nominal requirement is enforced at
  evaluation (`memory_oracle.rs`, "nominal borrow requires struct"). The scalar requirement for
  SharedBorrow is not stated anywhere in the schema, and no verifier-level test checks it. Not tested:
  a verifier-level rejection of a scalar SretBorrow or a struct SharedBorrow. Closing this needs a
  new ArgKind (struct / scalar), which is a schema change, not done here.
- SretBorrow/SretStore cross-target: the lowering exists, but whole functions with nominal storage
  still hit the function-level page-mapping ABI gate on AArch64/RISC-V (E0902), as with slices.
  Execution on those targets is not claimed.
- No execution of `SharedBorrow`/`SharedRead` cross-target (explicit E0902 by design).
