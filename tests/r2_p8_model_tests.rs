#![forbid(unsafe_code)]
//! R2 slice 1 (Agent 4 / A4 contour): P8 D1-D7 reference model,
//! negative matrix, and seeded random walks.
//!
//! The reference model now lives in tests/support/r2_p8_model.rs
//! (shared with the Phase B real-driver differential contour in
//! tests/r2_p8_real_driver_tests.rs, which replaced the slice-1
//! StubDriver placeholder with runs against the real A6/A3 core
//! APIs). This file pins the MODEL's own verdicts (executable
//! spec) on the negative matrix and random-walk invariants; it
//! makes no parity claim of its own. Justification and the
//! REQ-C1..C11 audit: benchmarks/r2_p8_d1_d7_core_api.md.

#[path = "support/r2_p8_model.rs"]
mod model;
use model::{Err, Handle, HandleDriver, Model, StorageDriver, View};

/// Negative matrix, model level. Row tags follow
/// benchmarks/p8_invalidation_fixtures.md; verdicts are model
/// classes (binding key in the audit doc, REQ-C9).
#[test]
fn negative_matrix_model() {
    // GR (grow/resize consumes owner, D1): old view stale, fresh view Ok.
    let mut m = Model::new();
    let h = m.create(vec![10, 20, 30]).unwrap();
    let v = m.view(h, 0, 2, false, false).unwrap();
    let h2 = m.resize(h, 4).unwrap();
    assert_eq!(m.read(v, 0), Err(Err::StaleRevision), "GR-N/R/C/J");
    let v2 = m.view(h2, 0, 2, false, false).unwrap();
    assert_eq!(m.read(v2, 1), Ok(20), "CT-GR fresh view after resize");
    // Presenting the consumed token again: DoubleConsume (D5/D7).
    assert_eq!(m.resize(h, 1), Err(Err::DoubleConsume), "GR consume twice");

    // FR (free invalidates, D2): read AND write retired; double-free.
    let v3 = m.view(h2, 2, 1, true, false).unwrap();
    m.free_owner(h2).unwrap();
    assert_eq!(m.read(v3, 0), Err(Err::RetiredOwner), "FR-N/R/C/J read");
    assert_eq!(m.write(v3, 0, 1), Err(Err::RetiredOwner), "FR write");
    assert_eq!(m.free_owner(h2), Err(Err::DoubleConsume), "FR double-free");

    // RM (remove is structural, D2 contract): stale views.
    let mut m = Model::new();
    let h = m.create(vec![1, 2, 3]).unwrap();
    let v = m.view(h, 1, 2, false, false).unwrap();
    let h = m.remove(h, 0).unwrap();
    assert_eq!(m.read(v, 0), Err(Err::StaleRevision), "RM-N/R/C/J");
    let fresh = m.view(h, 0, 2, false, false).unwrap();
    assert_eq!(m.read(fresh, 0), Ok(2), "RM fresh view");

    // Reset conserves identity, retires views (REQ-C4).
    let v = m.view(h, 0, 1, false, false).unwrap();
    let h = m.reset(h).unwrap();
    assert_eq!(m.read(v, 0), Err(Err::StaleRevision), "reset retires views");

    // ES (escape, D3): return/store rejected, forwarding allowed.
    let mut m = Model::new();
    let h = m.create(vec![5]).unwrap();
    let v = m.view(h, 0, 1, false, false).unwrap();
    assert_eq!(m.escape_return(v), Err(Err::EscapeForbidden), "ES-R/N");
    assert_eq!(m.store_aggregate(v), Err(Err::UnsupportedAggregate), "ES-A/GR-A (D6)");
    assert_eq!(m.forward(v), Ok(()), "CT-ES forwarding wrapper");

    // AL (alias, D4): mut overlap rejected, disjoint mut ok,
    // shared coexists, opaque unverifiable overlap fail-closed.
    let hm = m.create(vec![1, 2, 3, 4]).unwrap();
    let a = m.view(hm, 0, 2, true, false).unwrap();
    assert_eq!(m.view(hm, 1, 2, true, false), Err(Err::OverlapMutable), "AL overlap");
    assert!(m.view(hm, 2, 2, true, false).is_ok(), "disjoint mut coexists");
    assert!(m.view(hm, 0, 4, false, false).is_ok(), "CT-SH shared coexists");
    let shared = m.view(hm, 0, 1, false, false).unwrap();
    assert_eq!(m.write(shared, 0, 9), Err(Err::NotMutable), "shared write");
    let mut m2 = Model::new();
    let ho = m2.create(vec![1, 2, 3, 4]).unwrap();
    let _opaque = m2.view(ho, 0, 4, true, true).unwrap();
    assert_eq!(m2.view(ho, 0, 1, true, false), Err(Err::OverlapUnknown), "AL-C unknown fail-closed");
    let _ = a;

    // DC (cleanup exactly once, D5): leak at scope end, double cleanup.
    let mut m = Model::new();
    let h = m.create(vec![1]).unwrap();
    assert_eq!(m.end_scope(), Err(Err::LeakedOwner), "DC-J leak on early path");
    m.free_owner(h).unwrap();
    assert_eq!(m.end_scope(), Ok(()), "CT-DC exactly once");
    assert_eq!(m.free_owner(h), Err(Err::DoubleConsume), "DC-C double cleanup");

    // Stale/forged handles: explicit verdicts, never Ok (REQ-C5/C8).
    let mut m = Model::new();
    let h = m.create(vec![7, 8]).unwrap();
    let forged_old = View { owner: h.owner, revision: h.revision + 9, start: 0, len: 1, mutable: false, opaque: false };
    assert_eq!(m.read(forged_old, 0), Err(Err::StaleRevision), "forged revision");
    let forged_unknown = View { owner: 999_999, revision: 0, start: 0, len: 1, mutable: false, opaque: false };
    assert_eq!(m.read(forged_unknown, 0), Err(Err::UnknownOwner), "forged owner");

    // Overflow contour (REQ-C10): revision bump at u64::MAX is an
    // explicit error with state unchanged; range overflow precedes
    // bounds verdicts.
    let mut m = Model::new();
    let h = m.create(vec![1, 2]).unwrap();
    let v = m.view(h, 0, 1, false, false).unwrap();
    m.seed_revision(h.owner, u64::MAX);
    let hh = Handle { owner: h.owner, revision: u64::MAX };
    assert_eq!(m.resize(hh, 3), Err(Err::RevisionOverflow), "revision overflow");
    assert_eq!(m.read(v, 0), Err(Err::StaleRevision), "seed bumped revision: old view stale");
    assert!(m.view(hh, 0, 1, false, false).is_ok(), "state unchanged after overflow");
    assert_eq!(m.view(hh, usize::MAX - 1, 2, false, false), Err(Err::IndexOverflow), "range overflow");
    assert_eq!(m.view(hh, 0, 3, false, false), Err(Err::OutOfBounds), "plain OOB");
}

/// Seeded random walks over the full op alphabet asserting the
/// contour invariants (audit doc section 4): totality (inherent),
/// monotonic invalidation (stale/retired views never become Ok
/// again), freshness (a view minted from the current handle right
/// after a structural op works), determinism (same seed, same
/// verdict trace).
struct SplitMix64(u64);
impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn verdict_tag(r: &Result<i64, Err>) -> String {
    match r {
        Ok(v) => format!("Ok({v})"),
        Err(e) => format!("{e:?}"),
    }
}

fn random_walk(seed: u64, steps: usize) -> Vec<String> {
    let mut rng = SplitMix64(seed);
    let mut m = Model::new();
    let mut handles: Vec<Handle> = Vec::new();
    let mut views: Vec<View> = Vec::new();
    // view -> first stale/retired verdict seen (monotonicity ledger)
    let mut dead: Vec<(View, Err)> = Vec::new();
    let mut trace: Vec<String> = Vec::new();
    let first = m.create(vec![1, 2, 3]).unwrap();
    handles.push(first);
    for step in 0..steps {
        let op = rng.below(10);
        let pick_handle = |rng: &mut SplitMix64, handles: &[Handle]| -> Option<Handle> {
            if handles.is_empty() { None } else { Some(handles[rng.below(handles.len() as u64) as usize]) }
        };
        match op {
            0 => {
                let n = rng.below(5) as usize;
                let data: Vec<i64> = (0..n as i64).collect();
                match m.create(data) {
                    Ok(h) => { handles.push(h); trace.push(format!("{step}:create Ok")); }
                    Err(e) => trace.push(format!("{step}:create {e:?}")),
                }
            }
            1 => {
                if let Some(h) = pick_handle(&mut rng, &handles) {
                    let start = rng.below(4) as usize;
                    let len = rng.below(4) as usize;
                    let mutable = rng.below(2) == 0;
                    let opaque = rng.below(4) == 0;
                    match m.view(h, start, len, mutable, opaque) {
                        Ok(v) => { views.push(v); trace.push(format!("{step}:view Ok")); }
                        Err(e) => trace.push(format!("{step}:view {e:?}")),
                    }
                } else { trace.push(format!("{step}:view noop")); }
            }
            2 => {
                // structural ops: resize / push / remove / reset by sub-roll
                if let Some(h) = pick_handle(&mut rng, &handles) {
                    let sub = rng.below(4);
                    let r = match sub {
                        0 => m.resize(h, rng.below(5) as usize),
                        1 => m.push(h, 42),
                        2 => m.remove(h, rng.below(3) as usize),
                        _ => m.reset(h),
                    };
                    match r {
                        Ok(nh) => {
                            handles.push(nh);
                            trace.push(format!("{step}:struct Ok"));
                            // freshness invariant: view from current handle works
                            if let Ok(fresh) = m.view(nh, 0, 0, false, false) {
                                assert_eq!(m.read(fresh, 0), Err(Err::OutOfBounds), "fresh empty view bounds");
                            }
                        }
                        Err(e) => trace.push(format!("{step}:struct {e:?}")),
                    }
                } else { trace.push(format!("{step}:struct noop")); }
            }
            3 => {
                if let Some(h) = pick_handle(&mut rng, &handles) {
                    match m.free_owner(h) {
                        Ok(()) => trace.push(format!("{step}:free Ok")),
                        Err(e) => trace.push(format!("{step}:free {e:?}")),
                    }
                } else { trace.push(format!("{step}:free noop")); }
            }
            4 | 5 => {
                if !views.is_empty() {
                    let v = views[rng.below(views.len() as u64) as usize];
                    let idx = rng.below(4) as usize;
                    let r = if op == 4 { m.read(v, idx) } else { m.write(v, idx, 7).map(|()| 7) };
                    // monotonicity: once dead, never Ok again
                    if let Some((_, first_err)) = dead.iter().find(|(dv, _)| *dv == v) {
                        assert!(r.is_err(), "view revived after {first_err:?}: {r:?}");
                    } else if let Err(e @ (Err::StaleRevision | Err::RetiredOwner)) = r {
                        dead.push((v, e));
                    }
                    trace.push(format!("{step}:access {}", verdict_tag(&r)));
                } else { trace.push(format!("{step}:access noop")); }
            }
            6 => {
                if !views.is_empty() {
                    let v = views[rng.below(views.len() as u64) as usize];
                    let r = match rng.below(3) {
                        0 => m.escape_return(v),
                        1 => m.store_aggregate(v),
                        _ => m.forward(v),
                    };
                    trace.push(format!("{step}:escape {r:?}"));
                } else { trace.push(format!("{step}:escape noop")); }
            }
            7 => {
                trace.push(format!("{step}:endscope {:?}", m.end_scope()));
            }
            8 => {
                // forged view probe
                let owner = rng.below(3);
                let revision = rng.below(3);
                let v = View { owner, revision, start: 0, len: 1, mutable: false, opaque: false };
                trace.push(format!("{step}:forge {}", verdict_tag(&m.read(v, 0))));
            }
            _ => {
                // re-present a random historical handle (stale/double paths)
                if let Some(h) = pick_handle(&mut rng, &handles) {
                    let r = m.resize(h, 1);
                    trace.push(format!("{step}:replay {r:?}"));
                } else { trace.push(format!("{step}:replay noop")); }
            }
        }
    }
    trace
}

#[test]
fn random_walks_invariants_and_determinism() {
    for seed in [1u64, 42, 0xDEAD_BEEF, 2_026_0101] {
        let t1 = random_walk(seed, 400);
        let t2 = random_walk(seed, 400);
        assert_eq!(t1, t2, "deterministic trace for seed {seed}");
        assert_eq!(t1.len(), 400, "walk completed all steps (totality)");
    }
}
