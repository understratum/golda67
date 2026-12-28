//! Owner- and revision-bound frontend handles (P3 typed IDs).
//!
//! A `Scope` is one frontend table identity (owner token) plus its current
//! revision. Every `Id<K>` it mints carries that owner and revision, so a
//! handle resolves only against the table that produced it, in the revision
//! that produced it. The kind marker `K` keeps handle kinds apart at compile
//! time: a `SlotId` cannot be used where a `StrRef` is expected.
//!
//! Raw `usize` indices never resolve into a table without `Scope::remap`.
//! Fields of `Scope` and `Id` are private, so callers cannot forge a handle
//! or edit the owner/revision of an existing one.
//!
//! ```compile_fail
//! use golda::typed_ids::SlotId;
//! let _forged = SlotId { owner: 1, revision: 0, index: 0 };
//! ```
//!
//! ```compile_fail
//! use golda::typed_ids::{Scope, SlotKind, StrRef};
//! let scope = Scope::new();
//! let s: StrRef = scope.mint(0);
//! // a string handle is not a slot handle
//! let _ = scope.remap::<SlotKind>(s, 1);
//! ```
//!
//! ```compile_fail
//! use golda::typed_ids::Scope;
//! let scope = Scope::new();
//! let _ = scope.owner; // private field
//! ```

use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// Why a handle was refused. Each variant is a distinct, checked failure;
/// none of them falls back to using the raw index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemapError {
    /// The handle was minted by a different scope (different owner token).
    ForeignOwner { expected: u64, found: u64 },
    /// The handle belongs to an earlier revision of the same scope.
    StaleRevision { current: u64, found: u64 },
    /// The index is not present in the table being resolved against.
    OutOfRange { index: usize, len: usize },
}

impl RemapError {
    /// Stable diagnostic code for the frontend error mapping.
    pub fn code(&self) -> &'static str {
        match self {
            RemapError::ForeignOwner { .. } => "E0920",
            RemapError::StaleRevision { .. } => "E0921",
            RemapError::OutOfRange { .. } => "E0922",
        }
    }
}

/// Kind marker for local-slot handles.
#[derive(Debug)]
pub enum SlotKind {}
/// Kind marker for string-pool handles.
#[derive(Debug)]
pub enum StrKind {}

/// Identity of one table plus its current revision.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    owner: u64,
    revision: u64,
}

/// Local-slot scope (the frontend `locals` table).
pub type SlotScope = Scope;
/// String-pool scope (the frontend `strings` table).
pub type StrScope = Scope;

impl Default for Scope {
    fn default() -> Self {
        Self::new()
    }
}

impl Scope {
    /// A fresh owner token (process-unique) at revision 0.
    pub fn new() -> Self {
        Self {
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            revision: 0,
        }
    }

    pub fn owner(&self) -> u64 {
        self.owner
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Mint a handle for `index` in the current revision.
    pub fn mint<K>(&self, index: usize) -> Id<K> {
        Id {
            owner: self.owner,
            revision: self.revision,
            index,
            _kind: PhantomData,
        }
    }

    /// Start a new revision: every handle minted so far becomes stale.
    /// Called whenever the underlying table is replaced, truncated or taken.
    pub fn bump(&mut self) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("typed-id revision overflow");
    }

    /// Checked remap of a handle to a raw index into a table of length `len`.
    /// Order of checks: owner, then revision, then bounds.
    pub fn remap<K>(&self, id: Id<K>, len: usize) -> Result<usize, RemapError> {
        if id.owner != self.owner {
            return Err(RemapError::ForeignOwner {
                expected: self.owner,
                found: id.owner,
            });
        }
        if id.revision != self.revision {
            return Err(RemapError::StaleRevision {
                current: self.revision,
                found: id.revision,
            });
        }
        if id.index >= len {
            return Err(RemapError::OutOfRange {
                index: id.index,
                len,
            });
        }
        Ok(id.index)
    }
}

/// Opaque, `Copy` handle to one entry of one `Scope` revision, of kind `K`.
pub struct Id<K> {
    owner: u64,
    revision: u64,
    index: usize,
    _kind: PhantomData<fn() -> K>,
}

/// Handle to a local slot.
pub type SlotId = Id<SlotKind>;
/// Handle to a string-pool entry.
pub type StrRef = Id<StrKind>;

impl<K> Id<K> {
    /// Owner token of the scope that minted this handle.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Raw index. Read-only: resolving it into a table must go through
    /// `Scope::remap`, which performs the owner and revision checks.
    pub fn index(&self) -> usize {
        self.index
    }
}

/// Single owner of the SIR string pool.
///
/// Every writer (frontend interning, Futamura specialization, codegen symbols)
/// goes through this type and receives a `StrRef`. Raw `usize` indices exist
/// only at the SIR boundary: `index_of` produces the index that is stored in
/// `SirExpr::StrId`, and `adopt`/`resolve_index` accept an index read back
/// from SIR and mint a checked handle for it.
///
/// Visibility: entries pushed with `push_pending` are not resolvable by
/// `resolve`/`adopt` until `publish`. This keeps Futamura's behaviour exact:
/// during specialization, folding must not see strings it has interned but
/// not yet flushed into the program pool.
#[derive(Debug)]
pub struct StringPool {
    scope: StrScope,
    entries: Vec<String>,
    /// Entries `< visible` are resolvable by handle or by SIR index.
    visible: usize,
    dedup: std::collections::HashMap<String, StrRef>,
}

impl Default for StringPool {
    fn default() -> Self {
        Self::new()
    }
}

impl StringPool {
    /// An empty pool with a fresh owner.
    pub fn new() -> Self {
        Self::from_published(Vec::new())
    }

    /// Adopt a published (sealed) pool, e.g. the SIR pool of a finished program.
    pub fn from_published(entries: Vec<String>) -> Self {
        let visible = entries.len();
        let mut dedup = std::collections::HashMap::new();
        let scope = StrScope::new();
        for (i, s) in entries.iter().enumerate() {
            dedup.entry(s.clone()).or_insert_with(|| scope.mint(i));
        }
        Self {
            scope,
            entries,
            visible,
            dedup,
        }
    }

    /// Owner token of this pool (for diagnostics and identity checks).
    pub fn owner(&self) -> u64 {
        self.scope.owner()
    }

    /// Total number of entries, published or pending.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Interns `s` (deduplicated against published and interned entries) and
    /// publishes it. Returns the handle.
    pub fn intern(&mut self, s: String) -> StrRef {
        if let Some(&r) = self.dedup.get(&s) {
            return r;
        }
        let r = self.push_pending(s.clone());
        self.publish();
        self.dedup.insert(s, r);
        r
    }

    /// Appends `s` without deduplication and without publishing it.
    pub fn push_pending(&mut self, s: String) -> StrRef {
        let id = self.entries.len();
        self.entries.push(s);
        self.scope.mint(id)
    }

    /// Makes every pending entry resolvable.
    pub fn publish(&mut self) {
        self.visible = self.entries.len();
    }

    /// Resolves a handle to its published text. Refused for foreign owner,
    /// stale revision, or a pending (unpublished) entry.
    pub fn resolve(&self, r: StrRef) -> Result<&str, RemapError> {
        let idx = self.scope.remap(r, self.visible)?;
        Ok(&self.entries[idx])
    }

    /// Checked remap of a handle to the index stored in SIR. Accepts pending
    /// entries, because the index is what the program will contain once
    /// published.
    pub fn index_of(&self, r: StrRef) -> Result<usize, RemapError> {
        self.scope.remap(r, self.entries.len())
    }

    /// Boundary: mints a handle for an index read back from SIR. Pending
    /// entries are adoptable (the index is what the program will contain);
    /// only text reads through `resolve` / `resolve_index` require publication.
    pub fn adopt(&self, index: usize) -> Result<StrRef, RemapError> {
        if index >= self.entries.len() {
            return Err(RemapError::OutOfRange {
                index,
                len: self.entries.len(),
            });
        }
        Ok(self.scope.mint(index))
    }

    /// Boundary read: SIR index to published text (refused while pending).
    pub fn resolve_index(&self, index: usize) -> Result<&str, RemapError> {
        let r = self.adopt(index)?;
        self.resolve(r)
    }

    /// SIR snapshot of every entry (pending included), leaving the pool intact.
    /// The pool itself is not `Clone`: a copy would share the owner token and
    /// diverge silently.
    pub fn snapshot(&self) -> Vec<String> {
        self.entries.clone()
    }

    /// Seals the pool into the SIR representation.
    pub fn into_vec(mut self) -> Vec<String> {
        self.publish();
        self.entries
    }
}

/// Immutable slot table of one specialization (P3 S5).
///
/// Owner token plus a fixed length. The length never changes while the table
/// is in use: the table is created from the local table it describes, and a
/// later growth creates a new table. `adopt` is the SIR boundary (a raw
/// `usize` slot index in, a checked handle out). `index_of` is the egress
/// boundary (a handle back to a raw index, checked for owner, revision and
/// bounds). Handles are `Copy`, so forks of the table share one identity.
#[derive(Debug)]
pub struct SlotTable {
    scope: SlotScope,
    len: usize,
}

impl SlotTable {
    /// A table for `len` slots, owned by a fresh owner token.
    pub fn new(len: usize) -> Self {
        Self {
            scope: SlotScope::new(),
            len,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn owner(&self) -> u64 {
        self.scope.owner()
    }

    /// SIR boundary: a slot index read from SIR becomes a handle, if it is
    /// inside this table.
    pub fn adopt(&self, index: usize) -> Result<SlotId, RemapError> {
        if index >= self.len {
            return Err(RemapError::OutOfRange {
                index,
                len: self.len,
            });
        }
        Ok(self.scope.mint(index))
    }

    /// Egress boundary: a handle back to its raw index, after the owner,
    /// revision and bounds checks.
    pub fn index_of(&self, id: SlotId) -> Result<usize, RemapError> {
        self.scope.remap(id, self.len)
    }
}

// Manual impls: derives would require `K: Clone` etc., which the markers lack.
impl<K> Clone for Id<K> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<K> Copy for Id<K> {}
impl<K> PartialEq for Id<K> {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner && self.revision == other.revision && self.index == other.index
    }
}
impl<K> Eq for Id<K> {}
impl<K> std::hash::Hash for Id<K> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.owner.hash(state);
        self.revision.hash(state);
        self.index.hash(state);
    }
}
impl<K> std::fmt::Debug for Id<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Id")
            .field("owner", &self.owner)
            .field("revision", &self.revision)
            .field("index", &self.index)
            .finish()
    }
}
