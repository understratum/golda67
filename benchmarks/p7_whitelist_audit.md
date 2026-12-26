# P7 whitelist audit (hardening phase 3)

Every enabled certified rule in `src/trust.rs` × (checker exists? negative
tests exist?). Plan refs: `docs/SAFETY_PERFORMANCE_PLAN.md` §6.1 (rewrite
examples), §6.2 (trust boundaries), §7.1 (capsule contents), §14
(adversarial/regression checklist). No new rules were added in this packet.

## Expression rules (`check_rewrite_witness`)

| Rule (name) | Checker | Positive | Negatives (deny class) |
|---|---|---|---|
| add_zero_right | kept-operand, int type | p7_witness positive | PatternMismatch ×2, OperandType (float) |
| add_zero_left | kept-operand, int type | positive | OperandType (float) — phase 3 pin |
| sub_zero_right | kept-operand, int type | positive | PatternMismatch, OperandType (unknown slot) |
| mul_one_right | kept-operand, int type | positive | PatternMismatch, OperandType (float) — phase 3 pin |
| mul_one_left | kept-operand, int type | positive | OperandType (bool) |
| and_true_right | kept-operand, bool type | positive | PatternMismatch, OperandType (int) |
| or_false_right | kept-operand, bool type | positive | PatternMismatch, OperandType (int) — phase 3 pin |
| mul_zero_right | dropped-operand droppable() | positive | PatternMismatch, OperandType (float; Index operand — type class fires before trap class), DroppedEffect (Call), DroppedTrap is reachable via mul_zero_left div |
| mul_zero_left | dropped-operand droppable() | positive | DroppedTrap (Div operand) |
| bitxor_self_zero | dropped-operand droppable() | positive | PatternMismatch (unequal sides), DroppedTrap (Div sides), DroppedEffect (Call sides) — phase 3 pin |
| bounds_check_elimination | full pattern + range proof + elem_size + actual-length bound | positive (incl. len<actual control) | OperandType: inflated declared len, negative literal, float mask operand, negative frame interval, bool/f32 elem_size mismatch — all phase 1; DroppedEffect/DroppedTrap via fallback droppable |

Checker notes:
- Dropped-operand rules evaluate `droppable()` only after `int_typed()`;
  a Call inside the operand is reported DroppedEffect (specific class),
  other non-int operands OperandType. Deny in all cases.
- `droppable` denies Call/StdCall (effects), Div/Rem/SafeDiv and Index
  (traps); pure literals incl. FloatBits allowed (phase-1 fix).

## Statement rules (`check_stmt_witness`)

| Rule (name) | Checker | Positive | Negatives (deny class) |
|---|---|---|---|
| load_forwarding | pattern + recursive interference scan (calls, stores into base, rebinds of base/value — any nesting depth) | positive | DroppedEffect: intervening SliceSet / BufWrite / view creation (phase 1); nested If/While writes and value rebinds (phase 3, recursive scan fixes a confirmed Accept-hole) |
| dead_store_overwrite | pattern + dropped-code effect scan | positive | DroppedEffect: dropped BufWrite value, dropped Print (host call), effectful index, AllocBuf initializer — phase 1 |
| dead_local_store | pattern + dropped-init effect scan | positive | DroppedEffect: AllocBuf initializer — phase 1 |

## Capsules

| Mechanism | Checker | Negatives |
|---|---|---|
| function capsule (`check_function_capsule`) | dual-engine agreement + baseline==candidate on all cases | CaseMismatch, NoCases, SignatureMismatch, InvalidSir, UnknownFunction, CaseInconclusive (p7_witness) |
| region capsule (`check_region_capsule`) | closure (live-in definedness), 4-way agreement (tree/VM × baseline/candidate incl. observations) | InvalidRegion / RegionNotClosed / EngineDisagreement / CaseMismatch / CaseInconclusive by class; adversarial: shifted region, callee revision change, alias-graph difference, mid-case fuel exhaustion (factual index), region trap, VM-leg failure index — phase 2 |

## Plan §6.1 rows NOT enabled (no checker — honest boundary)

| Plan row | Status |
|---|---|
| tail-call lowering | not enabled — `UnknownRule` pinned by test |
| vectorization | not enabled — `UnknownRule` pinned by test |
| closed-form loop | not enabled — `UnknownRule` pinned by test |

These rows stay unsupported until a dedicated checker exists; the
unknown-rule deny guarantees they can never be silently "verified".

## Findings fixed in this packet

1. **bounds_check_elimination false-range hole** (phase 1): declared
   `len` was never compared with the array's actual length; idx 5 on a
   4-element array with declared len 8 accepted. Fixed: `len <= actual`.
2. **load_forwarding nested-interference hole** (phase 3): interference
   scan was top-level only; a conditional store inside `If`/`While`
   accepted. Fixed: recursive `stmt_interferes`.
3. **droppable(FloatBits)** (phase 1): pure float literal falsely denied
   DroppedEffect on valid f32-array witnesses. Fixed.

No enabled rule was found dishonest beyond the two holes above; no rule
needed demotion to unsupported/experimental in this packet.

## Addendum (integration packet, phase 3): fuel parity

Tree and VM fuel units are identical by construction and verified
exhaustively on an observation-emitting program: for every budget
0..=104 (full run), both engines agree on completion, `EvalError::Fuel`
on exhaustion, the partial observation prefix, and exact `fuel_used`
(`tests/p6_corpus_differential_tests.rs::p6_fuel_parity_sweep_mid_observation_stream`).
Units: tree = 1 tick per call entry / statement / expression node /
CfgGraph block step (`reference_eval::tick`); VM = same ticks bundled
per instruction at prepare time (`pending_fuel`), charged lump-sum.
No gap.
