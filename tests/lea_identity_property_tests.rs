//! C1 LEA-identity property grid: checker soundness/completeness
//! against an independent wrapping-i64 reference evaluator over
//! generated linear forms (exact reference, S9-grid style -- no
//! sufficiency shortcuts). For every generated pair: admit =>
//! evaluations equal on basis + random assignments (incl.
//! extremes); template-valid pairs admit; encoding/form-invalid
//! pairs deny.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, SirExpr, SirFunc, UnaryOp};
use golda::trust::check_lea_identity;

fn func() -> SirFunc {
    golda::compile_to_sir_with_tier(
        "pure fn f(a: int, b: int) -> int { return a }\nfn main() -> int { return f(1, 2) }",
        golda::ast::OptTier::O0,
    ).unwrap().funcs.into_iter().find(|f| f.name == "f").unwrap()
}
fn slot(f: &SirFunc, name: &str) -> usize {
    f.locals.iter().position(|l| l.name == name).expect("local exists")
}

fn var(s: usize) -> SirExpr { SirExpr::Var(s) }
fn int(v: i64) -> SirExpr { SirExpr::Int(v) }
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn add(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Add, l, r) }
fn sub(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Sub, l, r) }
fn mul(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Mul, l, r) }
fn lea(base: Option<SirExpr>, index: SirExpr, scale: u8, disp: i32) -> SirExpr {
    SirExpr::Lea {
        base: base.map(Box::new),
        index: Box::new(index),
        scale,
        disp,
    }
}

/// Independent wrapping reference evaluator (only the ops the
/// grid generates).
fn eval(e: &SirExpr, vals: &[i64]) -> i64 {
    match e {
        SirExpr::Int(c) => *c,
        SirExpr::Var(s) => vals[*s],
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let (l, r) = (eval(lhs, vals), eval(rhs, vals));
            match op {
                BinOp::Add => l.wrapping_add(r),
                BinOp::Sub => l.wrapping_sub(r),
                BinOp::Mul => l.wrapping_mul(r),
                _ => panic!("grid eval: op {op:?} not generated"),
            }
        }
        SirExpr::Unary { op: UnaryOp::Neg, expr } => eval(expr, vals).wrapping_neg(),
        SirExpr::Lea { base, index, scale, disp } => {
            let b = base.as_ref().map_or(0, |b| eval(b, vals));
            b.wrapping_add(eval(index, vals).wrapping_mul(i64::from(*scale)))
                .wrapping_add(i64::from(*disp))
        }
        other => panic!("grid eval: ungenerated form {other:?}"),
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 { self.next() % n }
    fn coin(&mut self) -> bool { self.next() & 1 == 0 }
}

/// coeff * atom, rendered either as Mul or as repeated Add/Sub
/// (small coeffs only), randomly.
fn scaled_term(rng: &mut Rng, atom: &SirExpr, coeff: i64) -> SirExpr {
    if coeff == 0 { return int(0); }
    if rng.coin() || coeff.abs() > 3 {
        return mul(atom.clone(), int(coeff));
    }
    // repeated addition of |coeff| copies, negated if negative
    let mag = coeff.unsigned_abs() as usize;
    let mut acc = atom.clone();
    for _ in 1..mag {
        acc = add(acc, atom.clone());
    }
    if coeff < 0 {
        SirExpr::Unary { op: UnaryOp::Neg, expr: Box::new(acc) }
    } else {
        acc
    }
}

#[test]
fn c1_lea_identity_property_grid() {
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let (a, b) = (var(sa), var(sb));
    let nslots = f.locals.len().max(sa + 1).max(sb + 1);
    let mut rng = Rng(0xC11E_A001_5EED);
    let scales: [u8; 4] = [1, 2, 4, 8];

    let mut valid_cases = 0u64;
    let mut perturbed_cases = 0u64;
    let mut admitted_cases = 0u64;

    let assignments: Vec<(i64, i64)> = {
        let mut v = vec![
            (0, 0), (1, 0), (0, 1), (1, 1), (-1, 1), (1, -1),
            (i64::MAX, 1), (1, i64::MIN), (i64::MIN, -1),
            (i64::MAX, i64::MAX), (-1, -1), (i64::MIN, i64::MIN),
        ];
        for _ in 0..40 {
            v.push((rng.next() as i64, rng.next() as i64));
        }
        v
    };

    for iter in 0..3000u64 {
        // Template: form = c0 + ca*a + cb*b representable as a
        // site Lea (single scaled atom, or base + scaled index).
        let template = rng.below(3);
        let disp_choices: [i32; 6] = [
            0, 5, -7,
            i32::MAX - 2, i32::MIN + 2,
            (rng.next() % 2000) as i32 - 1000,
        ];
        let disp = disp_choices[rng.below(6) as usize];
        let scale = scales[rng.below(4) as usize];
        let (ca, cb): (i64, i64) = match template {
            0 => (i64::from(scale), 0),
            1 => (0, i64::from(scale)),
            _ => {
                if rng.coin() { (1, i64::from(scale)) } else { (i64::from(scale), 1) }
            }
        };
        let after_template = match template {
            0 => lea(None, a.clone(), scale, disp),
            1 => lea(None, b.clone(), scale, disp),
            _ => {
                if ca == 1 {
                    lea(Some(a.clone()), b.clone(), scale, disp)
                } else {
                    lea(Some(b.clone()), a.clone(), scale, disp)
                }
            }
        };
        // Before: same linear form, randomly associated, with
        // occasional (+atom -atom) cancellation pairs inserted
        // (count decreases; Var atoms are droppable -> admissible).
        let mut before = add(
            add(scaled_term(&mut rng, &a, ca), scaled_term(&mut rng, &b, cb)),
            int(i64::from(disp)),
        );
        if rng.below(4) == 0 {
            let t = if rng.coin() { a.clone() } else { b.clone() };
            before = sub(add(before, t.clone()), t);
        }
        if rng.coin() {
            // random reassociation via a wrapping zero term
            before = add(before, int(0));
        }

        let mut after = after_template.clone();
        let mut expect_admit = true;
        match rng.below(5) {
            0 => {
                // valid pair, no perturbation
            }
            1 => {
                // scale 3 encoding (identity may still hold when
                // the true coeff is 3-shaped; template scales are
                // powers of two, so forms differ unless coeff==3
                // via template 2 with scale... templates never use
                // 3, so the coeffs differ; either way deny).
                after = match &after {
                    SirExpr::Lea { base, index, disp, .. } => SirExpr::Lea {
                        base: base.clone(),
                        index: index.clone(),
                        scale: 3,
                        disp: *disp,
                    },
                    _ => unreachable!(),
                };
                expect_admit = false;
                perturbed_cases += 1;
            }
            2 => {
                // disp off by one (const mismatch)
                after = match &after {
                    SirExpr::Lea { base, index, scale, disp } => SirExpr::Lea {
                        base: base.clone(),
                        index: index.clone(),
                        scale: *scale,
                        disp: disp.wrapping_add(1),
                    },
                    _ => unreachable!(),
                };
                expect_admit = false;
                perturbed_cases += 1;
            }
            3 => {
                // implied disp overflow: before const jumps past
                // i32 while after stays clamped at i32::MAX.
                before = add(before, int(3_000_000_000));
                let _ = iter;
                expect_admit = false;
                perturbed_cases += 1;
            }
            _ => {
                // swap shaped coeff: multiply true index coeff by
                // bumping scale to the next whitelist step.
                after = match &after {
                    SirExpr::Lea { base, index, scale, disp } => {
                        let s2 = scale.next_power_of_two().max(8).min(*scale * 2);
                        SirExpr::Lea {
                            base: base.clone(),
                            index: index.clone(),
                            scale: if s2 == *scale { 1 } else { s2 },
                            disp: *disp,
                        }
                    }
                    _ => unreachable!(),
                };
                expect_admit = false;
                perturbed_cases += 1;
            }
        }

        let verdict = check_lea_identity(&before, &after, &f);
        if expect_admit {
            assert_eq!(verdict, Ok(()), "iter {iter}: valid template must admit\nbefore={before:?}\nafter={after:?}");
            valid_cases += 1;
        } else {
            assert!(verdict.is_err(), "iter {iter}: perturbed must deny\nbefore={before:?}\nafter={after:?}\nverdict={verdict:?}");
        }
        if verdict.is_ok() {
            admitted_cases += 1;
            // Soundness: admitted => equal on every assignment.
            for (va, vb) in &assignments {
                let mut vals = vec![0i64; nslots];
                vals[sa] = *va;
                vals[sb] = *vb;
                assert_eq!(
                    eval(&before, &vals),
                    eval(&after, &vals),
                    "iter {iter}: admitted pair diverges at a={va} b={vb}\nbefore={before:?}\nafter={after:?}"
                );
            }
        }
    }
    assert!(valid_cases >= 400, "valid cases {valid_cases}");
    assert!(perturbed_cases >= 2000, "perturbed cases {perturbed_cases}");
    assert!(admitted_cases >= 400, "admitted cases {admitted_cases}");
    println!("c1 grid: valid={valid_cases} perturbed={perturbed_cases} admitted={admitted_cases}");
}
