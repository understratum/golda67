//! Owner- and revision-bound slot handles (P3 typed IDs, slice 1).
//!
//! A `SlotScope` is one frontend local-table identity. Every `SlotId` it mints
//! carries that scope's owner token and its current revision, so a handle can
//! only be resolved against the table that produced it, in the revision that
//! produced it. Raw `usize` slot indices are not accepted by `remap`.
//!
//! Fields of `SlotScope` and `SlotId` are private: callers cannot forge a
//! handle or edit the owner/revision of an existing one.
//!
//! ```compile_fail
//! use golda::typed_ids::SlotId;
//! let _forged = SlotId { owner: 1, revision: 0, index: 0 };
//! ```
//!
//! ```compile_fail
//! use golda::typed_ids::SlotScope;
//! let scope = SlotScope::new();
//! let _ = scope.owner; // private field
//! ```

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// Why a slot handle was refused. Each variant is a distinct, checked failure;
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

/// Identity of one local table plus its current revision.
#[derive(Debug, PartialEq, Eq)]
pub struct SlotScope {
    owner: u64,
    revision: u64,
}

impl Default for SlotScope {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotScope {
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
    pub fn mint(&self, index: usize) -> SlotId {
        SlotId {
            owner: self.owner,
            revision: self.revision,
            index,
        }
    }

    /// Start a new revision: every handle minted so far becomes stale.
    /// Called whenever the underlying table is replaced or taken.
    pub fn bump(&mut self) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("slot revision overflow");
    }

    /// Checked remap of a handle to a raw index into a table of length `len`.
    /// Order of checks: owner, then revision, then bounds.
    pub fn remap(&self, id: SlotId, len: usize) -> Result<usize, RemapError> {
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

/// Opaque, `Copy` handle to one local slot of one `SlotScope` revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotId {
    owner: u64,
    revision: u64,
    index: usize,
}

impl SlotId {
    /// Owner token of the scope that minted this handle.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Raw index. Read-only: resolving it into a table must go through
    /// `SlotScope::remap`, which performs the owner and revision checks.
    pub fn index(&self) -> usize {
        self.index
    }
}
