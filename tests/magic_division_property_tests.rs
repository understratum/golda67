//! Property grid for the constant-division magic sequences (trust.rs single source).
//!
//! Every case simulates the FULL emitted sequence, not only `(m, shift)`:
//!   signed:   hi = mulhs(x, m); if add { hi = hi.wrapping_add(x) }; hi >>= s;
//!             q = hi + (x as u64 >> 63); r = x - q*d   (all 64-bit wrapping)
//!   unsigned: q = mulhu(x, m) >> s;                    r = x - q*d   (wrapping)
//! and compares against an i128 / u128 reference (truncating division).
//!
//! Divisor classes: small, primes, powers of two (signed magic path only),
//! around 2^52 and 997 with neighbours, negative divisors (checked as |d|),
//! and the i64 edges. Dividend classes: 0, ±1, ±d·k and neighbours, ±2^52,
//! ±2^53 (and neighbours), i64 edges, plus a fixed-seed PRNG sample.

use golda::trust::{magic_signed_i64, magic_unsigned_i64};

/// Fixed-seed xorshift64*, so the grid is reproducible.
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

fn divisors() -> Vec<i64> {
    let mut v: Vec<i64> = vec![
        2, 3, 5, 6, 7, 9, 10, 11, 12, 13, 25, 100, 641, 996, 997, 998, 999, 1000, 1001,
        1009, 65_537, 1_000_000_007, 2_147_483_647, 4_294_967_295, 4_294_967_297,
    ];
    // around 2^52 and 2^53 (non-powers of two and powers)
    for base in [1i64 << 52, 1i64 << 53] {
        for off in -3i64..=3 {
            v.push(base + off);
        }
    }
    // powers of two (signed path only; unsigned returns None by contract)
    for k in 1..=62 {
        v.push(1i64 << k);
    }
    v.push(i64::MAX);
    v.push(i64::MAX - 1);
    v.retain(|&d| d >= 2);
    v.sort_unstable();
    v.dedup();
    v
}

fn dividends_for(d: i64, rng: &mut Rng) -> Vec<i64> {
    let mut xs: Vec<i64> = vec![
        0, 1, -1, 2, -2, 3, -3, 332, -332, 996, 997, 998, -997, -998,
        1 << 52, (1 << 52) - 1, (1 << 52) + 1, -(1 << 52), -(1 << 52) + 1, -(1 << 52) - 1,
        1 << 53, (1 << 53) - 1, (1 << 53) + 1, -(1 << 53), -(1 << 53) - 1,
        i64::MAX, i64::MAX - 1, i64::MIN, i64::MIN + 1,
    ];
    // multiples of d and neighbours, when they fit in i64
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
    for _ in 0..512 {
        xs.push(rng.next() as i64);
    }
    xs
}

fn signed_seq(x: i64, d: i64) -> (i64, i64) {
    let (m, s, add) = magic_signed_i64(d);
    let mut hi = ((i128::from(x) * i128::from(m)) >> 64) as i64;
    if add {
        hi = hi.wrapping_add(x);
    }
    if s > 0 {
        hi >>= s;
    }
    let sign = ((x as u64) >> 63) as i64;
    let q = hi.wrapping_add(sign);
    (q, x.wrapping_sub(q.wrapping_mul(d)))
}

fn unsigned_seq(x: u64, d: u64, m: u64, s: u8) -> (u64, u64) {
    let hi = ((u128::from(x) * u128::from(m)) >> 64) as u64;
    let q = if s > 0 { hi >> s } else { hi };
    (q, x.wrapping_sub(q.wrapping_mul(d)))
}

#[test]
fn signed_magic_sequence_matches_i128_reference() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut cases = 0usize;
    for d in divisors() {
        for x in dividends_for(d, &mut rng) {
            for dd in [d, -d] {
                if dd == i64::MIN {
                    continue;
                }
                let want_q = i128::from(x) / i128::from(dd);
                let want_r = i128::from(x) % i128::from(dd);
                // signed magic is defined for the positive divisor |dd|; negative divisors
                // are handled by negating the quotient (codegen contract).
                let pos = dd.abs();
                let (q, r) = signed_seq(x, pos);
                let (q, r) = if dd < 0 { (q.wrapping_neg(), r) } else { (q, r) };
                assert_eq!(i128::from(q), want_q, "signed q: {x} / {dd}");
                assert_eq!(i128::from(r), want_r, "signed r: {x} % {dd}");
                cases += 2;
            }
        }
    }
    assert!(cases > 10_000, "property grid too small: {cases}");
}

#[test]
fn unsigned_magic_sequence_matches_u128_reference() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut cases = 0usize;
    let mut fallback = 0usize;
    for d in divisors() {
        if (d as u64).is_power_of_two() {
            continue; // power-of-two divisors use shift/mask, not the magic path
        }
        let Some((m, s)) = magic_unsigned_i64(d) else {
            fallback += 1;
            continue; // None: the caller falls back to the signed path (contract)
        };
        // unsigned dividends: the full u64 range, including >= 2^63
        let mut xs: Vec<u64> = dividends_for(d, &mut rng)
            .into_iter()
            .map(|x| x as u64)
            .collect();
        xs.extend([u64::MAX, u64::MAX - 1, 1 << 63, (1 << 63) + 1, (1 << 63) - 1]);
        for x in xs {
            let du = d as u64;
            let (q, r) = unsigned_seq(x, du, m, s);
            assert_eq!(u128::from(q), u128::from(x) / u128::from(du), "unsigned q: {x} / {d}");
            assert_eq!(u128::from(r), u128::from(x) % u128::from(du), "unsigned r: {x} % {d}");
            cases += 2;
        }
    }
    assert!(cases > 10_000, "property grid too small: {cases}");
    println!("unsigned grid: cases={cases} divisors_without_magic={fallback}");
}

#[test]
fn constant_4503599627370496_mod_997_is_332_in_both_paths() {
    let x = 4_503_599_627_370_496i64;
    assert_eq!(x % 997, 332);
    assert_eq!(signed_seq(x, 997).1, 332);
    let (m, s) = magic_unsigned_i64(997).expect("997 has a 64-bit unsigned magic");
    assert_eq!(unsigned_seq(x as u64, 997, m, s).1, 332);
}
