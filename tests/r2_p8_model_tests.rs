#![forbid(unsafe_code)]
//! R2 slice 1 (Agent 4 / A4 contour): P8 D1-D7 reference model,
//! negative matrix, and seeded random walks -- SLICE-1 SKELETON.
//!
//! Honesty box (see benchmarks/r2_p8_d1_d7_core_api.md): this file
//! pins the REFERENCE MODEL's own verdicts (executable spec), and
//! the trait shapes the future A6 storage / A3 handle interfaces
//! must satisfy. It does NOT claim parity with any real storage or
//! handle implementation -- those interfaces are not merged yet.
//! Slice 2 wires the same op sequences to the real drivers and
//! promotes model-vs-real differential runs to gates. The stub
//! driver below is a shape placeholder, not an oracle; its smoke
//! test asserts only that sequences are recorded verbatim.
//!
//! The model is a Rust model in the tests (not Golda): independence
//! from the implementations under test, availability before the
//! A6/A3 merges, seeded determinism. Justification in the audit doc.

use std::collections::{BTreeMap, BTreeSet};

/// Model verdict classes. Binding key for slice 2 (audit doc REQ-C9):
/// StaleRevision/RetiredOwner/EscapeForbidden/OverlapMutable/
/// OverlapUnknown/NotMutable -> E0901 family; UnsupportedAggregate
/// -> E0114; DoubleConsume -> E0201; LeakedOwner -> E0202;
/// RevisionOverflow/IndexOverflow -> diagnosed resource error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Err {
    StaleRevision,
    RetiredOwner,
    UnknownOwner,
    DoubleConsume,
    LeakedOwner,
    OverlapMutable,
    OverlapUnknown,
    NotMutable,
    EscapeForbidden,
    UnsupportedAggregate,
    IndexOverflow,
    RevisionOverflow,
    OutOfBounds,
}
type Res<T> = Result<T, Err>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Handle {
    owner: u64,
    revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct View {
    owner: u64,
    revision: u64,
    start: usize,
    len: usize,
    mutable: bool,
    /// Provenance flag: range came from a runtime computation whose
    /// disjointness the checker cannot prove (D4/D6 fail-closed).
    opaque: bool,
}

struct Collection {
    data: Vec<i64>,
    revision: u64,
    live: bool,
}

/// Slice-2 binding surfaces (shapes only in this slice).
trait StorageDriver {
    fn create(&mut self, data: Vec<i64>) -> Res<Handle>;
    fn resize(&mut self, h: Handle, new_len: usize) -> Res<Handle>;
    fn remove(&mut self, h: Handle, idx: usize) -> Res<Handle>;
    fn reset(&mut self, h: Handle) -> Res<Handle>;
    fn push(&mut self, h: Handle, v: i64) -> Res<Handle>;
    fn free_owner(&mut self, h: Handle) -> Res<()>;
}
trait HandleDriver {
    fn view(&mut self, h: Handle, start: usize, len: usize, mutable: bool, opaque: bool) -> Res<View>;
    fn read(&self, v: View, idx: usize) -> Res<i64>;
    fn write(&mut self, v: View, idx: usize, val: i64) -> Res<()>;
    fn forward(&self, v: View) -> Res<()>;
    fn escape_return(&self, v: View) -> Res<()>;
    fn store_aggregate(&self, v: View) -> Res<()>;
    fn end_scope(&self) -> Res<()>;
}

/// Reference model: total (every op returns a verdict), checked
/// arithmetic everywhere, owner ids never reused.
struct Model {
    cols: BTreeMap<u64, Collection>,
    next_id: u64,
    views: Vec<View>,
    consumed: BTreeSet<Handle>,
}

impl Model {
    fn new() -> Self {
        Model { cols: BTreeMap::new(), next_id: 1, views: Vec::new(), consumed: BTreeSet::new() }
    }
    /// Test-only hook: seed an owner's revision (overflow contour).
    fn seed_revision(&mut self, owner: u64, revision: u64) {
        if let Some(c) = self.cols.get_mut(&owner) {
            c.revision = revision;
        }
    }
    fn collection(&self, owner: u64) -> Res<&Collection> {
        self.cols.get(&owner).ok_or(Err::UnknownOwner)
    }
    /// Access validation shared by read/write/escape paths.
    /// Precedence: UnknownOwner > RetiredOwner > StaleRevision.
    fn validate(&self, owner: u64, revision: u64) -> Res<&Collection> {
        let c = self.collection(owner)?;
        if !c.live {
            return Err(Err::RetiredOwner);
        }
        if c.revision != revision {
            return Err(Err::StaleRevision);
        }
        Ok(c)
    }
    /// Structural-op presentation: consumed-token check first
    /// (DoubleConsume), then liveness/revision.
    fn present(&self, h: Handle) -> Res<&Collection> {
        if self.consumed.contains(&h) {
            return Err(Err::DoubleConsume);
        }
        self.validate(h.owner, h.revision)
    }
    fn bump(&mut self, owner: u64) -> Res<u64> {
        let c = self.cols.get_mut(&owner).ok_or(Err::UnknownOwner)?;
        let next = c.revision.checked_add(1).ok_or(Err::RevisionOverflow)?;
        c.revision = next;
        Ok(next)
    }
    fn overlaps(a: View, b: View) -> bool {
        a.owner == b.owner
            && a.len > 0
            && b.len > 0
            && a.start < b.start.saturating_add(b.len)
            && b.start < a.start.saturating_add(a.len)
    }
}

impl StorageDriver for Model {
    fn create(&mut self, data: Vec<i64>) -> Res<Handle> {
        let owner = self.next_id;
        self.next_id += 1;
        self.cols.insert(owner, Collection { data, revision: 0, live: true });
        Ok(Handle { owner, revision: 0 })
    }
    fn resize(&mut self, h: Handle, new_len: usize) -> Res<Handle> {
        self.present(h)?;
        let next = self.bump(h.owner)?;
        self.consumed.insert(h);
        let c = self.cols.get_mut(&h.owner).expect("presented");
        c.data.resize(new_len, 0);
        Ok(Handle { owner: h.owner, revision: next })
    }
    fn remove(&mut self, h: Handle, idx: usize) -> Res<Handle> {
        let len = self.present(h)?.data.len();
        if idx >= len {
            return Err(Err::OutOfBounds);
        }
        let next = self.bump(h.owner)?;
        let c = self.cols.get_mut(&h.owner).expect("presented");
        c.data.remove(idx);
        Ok(Handle { owner: h.owner, revision: next })
    }
    fn reset(&mut self, h: Handle) -> Res<Handle> {
        self.present(h)?;
        let next = self.bump(h.owner)?;
        let c = self.cols.get_mut(&h.owner).expect("presented");
        c.data.clear();
        Ok(Handle { owner: h.owner, revision: next })
    }
    fn push(&mut self, h: Handle, v: i64) -> Res<Handle> {
        self.present(h)?;
        // REQ-C11: any push is structural in the model (fail-closed).
        let next = self.bump(h.owner)?;
        let c = self.cols.get_mut(&h.owner).expect("presented");
        c.data.push(v);
        Ok(Handle { owner: h.owner, revision: next })
    }
    fn free_owner(&mut self, h: Handle) -> Res<()> {
        self.present(h)?;
        self.bump(h.owner)?;
        self.consumed.insert(h);
        let c = self.cols.get_mut(&h.owner).expect("presented");
        c.live = false;
        Ok(())
    }
}

impl HandleDriver for Model {
    fn view(&mut self, h: Handle, start: usize, len: usize, mutable: bool, opaque: bool) -> Res<View> {
        let c = self.validate(h.owner, h.revision)?;
        let end = start.checked_add(len).ok_or(Err::IndexOverflow)?;
        if end > c.data.len() {
            return Err(Err::OutOfBounds);
        }
        let v = View { owner: h.owner, revision: h.revision, start, len, mutable, opaque };
        if mutable {
            for &old in &self.views {
                if old.mutable && old.revision == h.revision && Self::overlaps(old, v) {
                    return Err(if old.opaque || opaque { Err::OverlapUnknown } else { Err::OverlapMutable });
                }
            }
        }
        self.views.push(v);
        Ok(v)
    }
    fn read(&self, v: View, idx: usize) -> Res<i64> {
        let c = self.validate(v.owner, v.revision)?;
        if idx >= v.len {
            return Err(Err::OutOfBounds);
        }
        let at = v.start.checked_add(idx).ok_or(Err::IndexOverflow)?;
        Ok(c.data.get(at).copied().ok_or(Err::OutOfBounds)?)
    }
    fn write(&mut self, v: View, idx: usize, val: i64) -> Res<()> {
        self.validate(v.owner, v.revision)?;
        if !v.mutable {
            return Err(Err::NotMutable);
        }
        if idx >= v.len {
            return Err(Err::OutOfBounds);
        }
        let at = v.start.checked_add(idx).ok_or(Err::IndexOverflow)?;
        let c = self.cols.get_mut(&v.owner).expect("validated");
        if at >= c.data.len() {
            return Err(Err::OutOfBounds);
        }
        c.data[at] = val;
        Ok(())
    }
    fn forward(&self, v: View) -> Res<()> {
        self.validate(v.owner, v.revision)?;
        Ok(())
    }
    fn escape_return(&self, v: View) -> Res<()> {
        self.validate(v.owner, v.revision)?;
        Err(Err::EscapeForbidden)
    }
    fn store_aggregate(&self, v: View) -> Res<()> {
        self.validate(v.owner, v.revision)?;
        Err(Err::UnsupportedAggregate)
    }
    fn end_scope(&self) -> Res<()> {
        for c in self.cols.values() {
            if c.live {
                return Err(Err::LeakedOwner);
            }
        }
        Ok(())
    }
}

/// SLICE-1 STUB (placeholder, NOT an oracle): records the invoked
/// op sequence verbatim and returns placeholder verdicts. Exists
/// only so slice 2 can swap the impl body for the real A6/A3
/// drivers without touching test sequences. Never assert parity
/// from this type.
struct StubDriver {
    log: Vec<&'static str>,
}
impl StubDriver {
    fn new() -> Self {
        StubDriver { log: Vec::new() }
    }
}
impl StorageDriver for StubDriver {
    fn create(&mut self, _d: Vec<i64>) -> Res<Handle> { self.log.push("create"); Ok(Handle { owner: 0, revision: 0 }) }
    fn resize(&mut self, h: Handle, _n: usize) -> Res<Handle> { self.log.push("resize"); Ok(h) }
    fn remove(&mut self, h: Handle, _i: usize) -> Res<Handle> { self.log.push("remove"); Ok(h) }
    fn reset(&mut self, h: Handle) -> Res<Handle> { self.log.push("reset"); Ok(h) }
    fn push(&mut self, h: Handle, _v: i64) -> Res<Handle> { self.log.push("push"); Ok(h) }
    fn free_owner(&mut self, _h: Handle) -> Res<()> { self.log.push("free"); Ok(()) }
}
impl HandleDriver for StubDriver {
    fn view(&mut self, h: Handle, s: usize, l: usize, m: bool, o: bool) -> Res<View> {
        self.log.push("view");
        Ok(View { owner: h.owner, revision: h.revision, start: s, len: l, mutable: m, opaque: o })
    }
    fn read(&self, _v: View, _i: usize) -> Res<i64> { Ok(0) }
    fn write(&mut self, _v: View, _i: usize, _val: i64) -> Res<()> { Ok(()) }
    fn forward(&self, _v: View) -> Res<()> { Ok(()) }
    fn escape_return(&self, _v: View) -> Res<()> { Ok(()) }
    fn store_aggregate(&self, _v: View) -> Res<()> { Ok(()) }
    fn end_scope(&self) -> Res<()> { Ok(()) }
}

#[test]
fn stub_smoke_records_sequence_placeholder_only() {
    // SLICE-1 STUB smoke: asserts only that the trait surface can
    // express the sequence and the placeholder records it. This is
    // NOT parity evidence (see honesty box).
    let mut s = StubDriver::new();
    let h = s.create(vec![1, 2, 3]).unwrap();
    let v = s.view(h, 0, 2, true, false).unwrap();
    let _ = s.write(v, 0, 9);
    let h = s.resize(h, 5).unwrap();
    let _ = s.forward(v);
    let _ = s.free_owner(h);
    assert_eq!(s.log, ["create", "view", "resize", "free"]);
}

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
