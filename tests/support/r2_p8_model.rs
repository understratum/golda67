//! Shared R2 P8 reference model (extracted from tests/r2_p8_model_tests.rs
//! in Phase B; used by the model tests and the real-driver differential
//! contour). Model verdict classes are the binding key (REQ-C9).

use std::collections::{BTreeMap, BTreeSet};

/// Model verdict classes. Binding key for slice 2 (audit doc REQ-C9):
/// StaleRevision/RetiredOwner/EscapeForbidden/OverlapMutable/
/// OverlapUnknown/NotMutable -> E0901 family; UnsupportedAggregate
/// -> E0114; DoubleConsume -> E0201; LeakedOwner -> E0202;
/// RevisionOverflow/IndexOverflow -> diagnosed resource error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Err {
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
pub type Res<T> = Result<T, Err>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Handle {
    pub owner: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct View {
    pub owner: u64,
    pub revision: u64,
    pub start: usize,
    pub len: usize,
    pub mutable: bool,
    /// Provenance flag: range came from a runtime computation whose
    /// disjointness the checker cannot prove (D4/D6 fail-closed).
    pub opaque: bool,
}

pub struct Collection {
    pub data: Vec<i64>,
    pub revision: u64,
    pub live: bool,
}

/// Slice-2 binding surfaces (shapes only in this slice).
pub trait StorageDriver {
    fn create(&mut self, data: Vec<i64>) -> Res<Handle>;
    fn resize(&mut self, h: Handle, new_len: usize) -> Res<Handle>;
    fn remove(&mut self, h: Handle, idx: usize) -> Res<Handle>;
    fn reset(&mut self, h: Handle) -> Res<Handle>;
    fn push(&mut self, h: Handle, v: i64) -> Res<Handle>;
    fn free_owner(&mut self, h: Handle) -> Res<()>;
}
pub trait HandleDriver {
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
pub struct Model {
    cols: BTreeMap<u64, Collection>,
    next_id: u64,
    views: Vec<View>,
    consumed: BTreeSet<Handle>,
}

impl Model {
    pub fn new() -> Self {
        Model { cols: BTreeMap::new(), next_id: 1, views: Vec::new(), consumed: BTreeSet::new() }
    }
    /// Test-only hook: seed an owner's revision (overflow contour).
    pub fn seed_revision(&mut self, owner: u64, revision: u64) {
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

