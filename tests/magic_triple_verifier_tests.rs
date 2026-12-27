//! S9/C2 magic-triple verifier (trust.rs F5): checker pins, admission
//! algebra, runtime-frame predicate, and a property grid validating
//! the emitted sequences against i128/u128 reference division.
//! The signed sequence simulated here is codegen-exact (post-shift
//! sign correction `(q2 as u64) >> 63`, as emitted by the template);
//! the pre-existing agent-2 grid in `magic_division_property_tests`
//! simulates the equivalent dividend-sign correction form.
#![forbid(unsafe_code)]

use golda::ast::{Interval, LocalSlot, SuperoptReport, Type};
use golda::trust::{admit_magic_signed, admit_magic_unsigned, admit_runtime_magic,
                   check_magic_triple_signed, check_magic_triple_unsigned, check_runtime_magic_frame,
                   magic_signed_i64, magic_unsigned_i64, Policy};

/// Fixed-seed xorshift64* (same generator family as the agent-2 grid).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
fn s9_verifier_accepts_synthesized_triples() {
    for d in [3i64, 5, 6, 7, 9, 10, 11, 25, 100, 997, 65537, 1_000_000_007,
              2_147_483_647, (1i64 << 52) + 1, (1i64 << 53) - 1, i64::MAX - 1, i64::MAX] {
        let (m, s, add) = magic_signed_i64(d);
        assert!(check_magic_triple_signed(d, m, s, add), "signed synthesis rejected: d={d} m={m} s={s} add={add}");
        if let Some((mu, su)) = magic_unsigned_i64(d) {
            assert!(check_magic_triple_unsigned(d as u64, mu, su), "unsigned synthesis rejected: d={d} m={mu} s={su}");
        }
    }
    // Power-of-two signed special case, exactly as synthesized.
    for k in 1..=62u32 {
        let d = 1i64 << k;
        let (m, s, add) = magic_signed_i64(d);
        assert!(check_magic_triple_signed(d, m, s, add), "pow2 signed rejected: d={d}");
        // Unsigned verifier domain excludes pow2 (shift/mask fastpaths
        // own them in codegen); even the exact round-up pair denies.
        assert!(!check_magic_triple_unsigned(d as u64, 1u64 << (64 - k), 0), "pow2 unsigned admitted: d={d}");
    }
}

#[test]
fn s9_verifier_rejects_conflation_and_perturbations() {
    let d = 5i64;
    let (ms, ss, adds) = magic_signed_i64(d);
    let (mu, su) = magic_unsigned_i64(d).unwrap();
    assert_ne!(ms as u64, mu, "test premise: signed/unsigned magics differ for d=5");
    // Signed/unsigned conflation denies both directions.
    assert!(!check_magic_triple_unsigned(d as u64, ms as u64, ss), "signed triple accepted as unsigned");
    assert!(!check_magic_triple_signed(d, mu as i64, su, (mu as i64) < 0), "unsigned triple accepted as signed");
    // Off-by-one multiplier, shift, and flipped add deny.
    assert!(!check_magic_triple_signed(d, ms.wrapping_add(1), ss, adds));
    assert!(!check_magic_triple_signed(d, ms, ss + 1, adds));
    assert!(!check_magic_triple_signed(d, ms, ss, !adds));
    assert!(!check_magic_triple_unsigned(d as u64, mu.wrapping_add(1), su));
    assert!(!check_magic_triple_unsigned(d as u64, mu, su + 1));
    // Wrong pow2-special parameters deny.
    let (mp, sp, ap) = magic_signed_i64(8);
    assert!(!check_magic_triple_signed(8, mp, sp + 1, ap));
    assert!(!check_magic_triple_signed(8, mp, sp, false));
    assert!(!check_magic_triple_signed(8, mp.wrapping_add(1), sp, ap));
    // Domain: d < 2 (incl. the trap divisors 0/-1) and shift > 63 deny.
    assert!(!check_magic_triple_signed(1, ms, ss, adds));
    assert!(!check_magic_triple_signed(0, ms, ss, adds));
    assert!(!check_magic_triple_signed(-7, ms, ss, adds));
    assert!(!check_magic_triple_signed(d, ms, 64, adds));
    assert!(!check_magic_triple_unsigned(1, mu, su));
    assert!(!check_magic_triple_unsigned(0, mu, su));
    assert!(!check_magic_triple_unsigned(d as u64, mu, 64));
    // Perturbations deny across a divisor sample too.
    for d in [7i64, 10, 100, 997] {
        let (m, s, a) = magic_signed_i64(d);
        assert!(!check_magic_triple_signed(d, m.wrapping_sub(1), s, a), "m-1 accepted d={d}");
        assert!(!check_magic_triple_signed(d, m, s, !a), "add-flip accepted d={d}");
        if let Some((mu, su)) = magic_unsigned_i64(d) {
            assert!(!check_magic_triple_unsigned(d as u64, mu.wrapping_sub(1), su), "u m-1 accepted d={d}");
        }
    }
}

#[test]
fn s9_admit_magic_counter_algebra() {
    let d = 5i64;
    let (m, s, a) = magic_signed_i64(d);
    // Accept: admitted under both policies, counted once.
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut rep = SuperoptReport::default();
        assert!(admit_magic_signed(d, m, s, a, policy, &mut rep));
        assert_eq!(rep.p7_admitted, 1);
        assert_eq!(rep.p7_rejected_pattern_mismatch, 0);
    }
    // Deny (wrong triple): Certified rejects; Legacy admits with record.
    let mut rep = SuperoptReport::default();
    assert!(!admit_magic_signed(d, m.wrapping_add(1), s, a, Policy::Certified, &mut rep), "Certified must reject bad triple");
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_magic_signed(d, m.wrapping_add(1), s, a, Policy::Legacy, &mut rep), "Legacy admits with record");
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 1);
    // Unsigned conflation through the admit gate denies under Certified.
    let mut rep = SuperoptReport::default();
    assert!(!admit_magic_unsigned(d, m as u64, s, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
}

fn locals_fixture() -> Vec<LocalSlot> {
    vec![
        LocalSlot { name: "d_refined".into(), ty: Type::Int(Interval::range(2, 100)), qword_count: 1 },
        LocalSlot { name: "d_plain".into(), ty: Type::int(), qword_count: 1 },
        LocalSlot { name: "flag".into(), ty: Type::Bool, qword_count: 1 },
    ]
}

#[test]
fn s9_runtime_magic_frame_predicate() {
    let locals = locals_fixture();
    let nonneg = Interval::range(0, 100);
    let full = Interval::full_i64();
    // Slot interval >= 2 + dividend >= 0 admits; anything unproven denies.
    assert!(check_runtime_magic_frame(&locals, 0, &nonneg));
    assert!(!check_runtime_magic_frame(&locals, 1, &nonneg), "unrefined divisor slot");
    assert!(!check_runtime_magic_frame(&locals, 0, &full), "unproven dividend");
    assert!(!check_runtime_magic_frame(&locals, 2, &nonneg), "non-int divisor slot");
    assert!(!check_runtime_magic_frame(&locals, 99, &nonneg), "out-of-frame slot");
    // Counter algebra mirrors the other admit gates (OperandType class).
    let mut rep = SuperoptReport::default();
    assert!(!admit_runtime_magic(&locals, 1, &nonneg, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_runtime_magic(&locals, 1, &nonneg, Policy::Legacy, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 1);
    let mut rep = SuperoptReport::default();
    assert!(admit_runtime_magic(&locals, 0, &nonneg, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_admitted, 1);
}

/// Codegen-exact signed sequence (imulhi; optional +x; sar; sign
/// correction from the POST-shift value, as emitted).
fn signed_seq_codegen(x: i64, m: i64, s: u8, add: bool) -> i64 {
    let mut hi = ((i128::from(x) * i128::from(m)) >> 64) as i64;
    if add {
        hi = hi.wrapping_add(x);
    }
    if s > 0 {
        hi >>= s;
    }
    hi.wrapping_add(((hi as u64) >> 63) as i64)
}

fn unsigned_seq(x: u64, m: u64, s: u8) -> u64 {
    let hi = ((u128::from(x) * u128::from(m)) >> 64) as u64;
    if s > 0 { hi >> s } else { hi }
}

fn dividends(d: i64, rng: &mut Rng) -> Vec<i64> {
    let mut xs: Vec<i64> = vec![
        0, 1, -1, 2, -2, 3, -3,
        i64::MAX, i64::MAX - 1, i64::MIN, i64::MIN + 1,
        1 << 52, -(1 << 52), 1 << 53, -(1 << 53),
    ];
    for k in [1i64, 2, 3, 997, 1 << 20, 1 << 40] {
        if let Some(m) = d.checked_mul(k) {
            for off in -1i64..=1 {
                if let Some(x) = m.checked_add(off) {
                    xs.push(x);
                    xs.push(-x);
                }
            }
        }
    }
    for _ in 0..16 {
        xs.push(rng.next() as i64);
    }
    xs
}

fn dividends_u(d: u64, rng: &mut Rng) -> Vec<u64> {
    let mut xs: Vec<u64> = vec![0, 1, 2, u64::MAX, u64::MAX - 1, 1 << 63, (1 << 63) - 1];
    for k in [1u64, 2, 3, 997, 1 << 20, 1 << 40] {
        if let Some(m) = d.checked_mul(k) {
            for off in [0u64, 1] {
                if let Some(x) = m.checked_add(off) {
                    xs.push(x);
                }
            }
            if m > 0 {
                xs.push(m - 1);
            }
        }
    }
    for _ in 0..16 {
        xs.push(rng.next());
    }
    xs
}

#[test]
fn s9_magic_grid_vs_i128_u128_reference() {
    let mut divisors: Vec<i64> = (2..=2048).collect();
    divisors.extend([
        65521, 65537, 999_983, 1_000_000_007,
        (1 << 31) - 1, (1 << 31) + 1, (1i64 << 32) - 1, (1i64 << 32) + 1,
        (1i64 << 52) - 1, (1i64 << 52) + 1, (1i64 << 53) - 1, (1i64 << 53) + 1,
        i64::MAX - 1, i64::MAX,
    ]);
    for k in 1..=62u32 {
        divisors.push(1i64 << k);
    }
    divisors.sort_unstable();
    divisors.dedup();

    let mut cases = 0usize;
    let mut unsigned_none = 0usize;
    let mut rng = Rng(0x51AB_3F9E_77C1_2905);
    // Signed: every synthesized triple verifies AND the emitted
    // sequence computes the true truncating quotient (i128 oracle).
    for &d in &divisors {
        let (m, s, add) = magic_signed_i64(d);
        assert!(check_magic_triple_signed(d, m, s, add), "verifier rejects synthesis: d={d}");
        assert!(s <= 63, "synthesis shift out of verifier domain: d={d} s={s}");
        for x in dividends(d, &mut rng) {
            let q = signed_seq_codegen(x, m, s, add);
            assert_eq!(i128::from(q), i128::from(x) / i128::from(d), "signed q: {x} / {d}");
            assert_eq!(i128::from(x) - i128::from(q) * i128::from(d), i128::from(x) % i128::from(d), "signed r: {x} % {d}");
            cases += 2;
        }
    }
    // Unsigned: same, u128 oracle; None fallbacks counted (signed path).
    for &d in &divisors {
        if (d as u64).is_power_of_two() {
            continue; // synthesis contract: non-pow2 only (fastpaths own pow2)
        }
        let du = d as u64;
        match magic_unsigned_i64(d) {
            Some((m, s)) => {
                assert!(check_magic_triple_unsigned(du, m, s), "verifier rejects unsigned synthesis: d={d}");
                for x in dividends_u(du, &mut rng) {
                    let q = unsigned_seq(x, m, s);
                    assert_eq!(u128::from(q), u128::from(x) / u128::from(du), "unsigned q: {x} / {d}");
                    cases += 1;
                }
            }
            None => unsigned_none += 1,
        }
    }
    assert!(cases >= 36_000, "property grid too small: {cases}");
    println!("S9_GRID cases={cases} unsigned_none={unsigned_none} divisors={}", divisors.len());
}
