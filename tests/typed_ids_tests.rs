//! P3 typed IDs, slice 1: owner/revision-bound slot handles and checked remap.
//! Compile-fail cases (private fields, forged handles) are doctests in
//! `src/typed_ids.rs`; this file covers the runtime refusal paths.

use golda::typed_ids::{RemapError, SlotScope};

#[test]
fn own_handle_remaps_to_its_index() {
    let scope = SlotScope::new();
    let id = scope.mint(3);
    assert_eq!(scope.remap(id, 4), Ok(3));
    assert_eq!(id.index(), 3);
    assert_eq!(id.owner(), scope.owner());
    assert_eq!(id.revision(), scope.revision());
}

#[test]
fn foreign_owner_is_refused() {
    let a = SlotScope::new();
    let b = SlotScope::new();
    assert_ne!(a.owner(), b.owner());
    let id = a.mint(0);
    match b.remap(id, 8) {
        Err(RemapError::ForeignOwner { expected, found }) => {
            assert_eq!(expected, b.owner());
            assert_eq!(found, a.owner());
        }
        other => panic!("expected ForeignOwner, got {other:?}"),
    }
    assert_eq!(RemapError::ForeignOwner { expected: 0, found: 0 }.code(), "E0920");
}

#[test]
fn stale_revision_is_refused_after_bump() {
    let mut scope = SlotScope::new();
    let old = scope.mint(1);
    scope.bump();
    assert_eq!(scope.revision(), 1);
    match scope.remap(old, 4) {
        Err(RemapError::StaleRevision { current, found }) => {
            assert_eq!(current, 1);
            assert_eq!(found, 0);
        }
        other => panic!("expected StaleRevision, got {other:?}"),
    }
    // A handle minted after the bump is current again.
    let fresh = scope.mint(1);
    assert_eq!(scope.remap(fresh, 4), Ok(1));
    assert_eq!(RemapError::StaleRevision { current: 1, found: 0 }.code(), "E0921");
}

#[test]
fn reused_index_does_not_revive_old_handle() {
    // Models frontend truncation: a popped slot whose index is re-allocated.
    let mut scope = SlotScope::new();
    let popped = scope.mint(2);
    scope.bump(); // pop
    let reallocated = scope.mint(2); // same index, new revision
    assert_eq!(scope.remap(reallocated, 3), Ok(2));
    assert!(matches!(
        scope.remap(popped, 3),
        Err(RemapError::StaleRevision { .. })
    ));
}

#[test]
fn out_of_range_is_refused() {
    let scope = SlotScope::new();
    let id = scope.mint(5);
    assert_eq!(
        scope.remap(id, 5),
        Err(RemapError::OutOfRange { index: 5, len: 5 })
    );
    assert_eq!(RemapError::OutOfRange { index: 5, len: 5 }.code(), "E0922");
}

#[test]
fn checks_run_in_owner_revision_bounds_order() {
    // Foreign and stale and out-of-range at once: owner wins, then revision.
    let mut a = SlotScope::new();
    let stale_foreign = a.mint(99);
    a.bump();
    let b = SlotScope::new();
    assert!(matches!(
        b.remap(stale_foreign, 0),
        Err(RemapError::ForeignOwner { .. })
    ));
    let mut same = SlotScope::new();
    let old = same.mint(99);
    same.bump();
    assert!(matches!(
        same.remap(old, 0),
        Err(RemapError::StaleRevision { .. })
    ));
}

#[test]
fn owners_are_process_unique() {
    let owners: Vec<u64> = (0..64).map(|_| SlotScope::new().owner()).collect();
    let mut sorted = owners.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), owners.len());
}
