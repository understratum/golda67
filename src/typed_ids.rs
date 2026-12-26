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
