//! P3 typed IDs, slice 1: owner/revision-bound slot handles and checked remap.
//! Compile-fail cases (private fields, forged handles) are doctests in
//! `src/typed_ids.rs`; this file covers the runtime refusal paths.

use golda::typed_ids::{RemapError, SlotKind, SlotScope};

#[test]
fn own_handle_remaps_to_its_index() {
    let scope = SlotScope::new();
    let id = scope.mint::<SlotKind>(3);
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
    let id = a.mint::<SlotKind>(0);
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
    let old = scope.mint::<SlotKind>(1);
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
    let fresh = scope.mint::<SlotKind>(1);
    assert_eq!(scope.remap(fresh, 4), Ok(1));
    assert_eq!(RemapError::StaleRevision { current: 1, found: 0 }.code(), "E0921");
}

#[test]
fn reused_index_does_not_revive_old_handle() {
    // Models frontend truncation: a popped slot whose index is re-allocated.
    let mut scope = SlotScope::new();
    let popped = scope.mint::<SlotKind>(2);
    scope.bump(); // pop
    let reallocated = scope.mint::<SlotKind>(2); // same index, new revision
    assert_eq!(scope.remap(reallocated, 3), Ok(2));
    assert!(matches!(
        scope.remap(popped, 3),
        Err(RemapError::StaleRevision { .. })
    ));
}

#[test]
fn out_of_range_is_refused() {
    let scope = SlotScope::new();
    let id = scope.mint::<SlotKind>(5);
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
    let stale_foreign = a.mint::<SlotKind>(99);
    a.bump();
    let b = SlotScope::new();
    assert!(matches!(
        b.remap(stale_foreign, 0),
        Err(RemapError::ForeignOwner { .. })
    ));
    let mut same = SlotScope::new();
    let old = same.mint::<SlotKind>(99);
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

// ---- site-level (P3 S2–S3): programs through the frontend typed boundary ----

use golda::ast::OptTier;
use golda::verified::VerifiedRevision;

fn sir(src: &str) -> golda::ast::CompiledProgram {
    golda::compile_to_sir_with_tier(src, OptTier::O0).expect("program must compile to SIR")
}

#[test]
fn string_literals_and_locals_survive_the_typed_boundary() {
    // Repeated literal (dedup through the typed core), nested blocks (slot pops),
    // and a helper function (separate local table) must verify as one revision.
    let src = r#"
        fn helper(a: int) -> int {
            let t = a + 1
            if t > 2 { let u = t * 2
                return u }
            return t
        }
        fn main() -> int {
            let s = "hello"
            let w = "world"
            let again = "hello"
            if s == again { let inner = "nested" }
            print(s)
            print(w)
            return helper(3)
        }
    "#;
    let program = sir(src);
    for lit in ["hello", "world", "nested"] {
        assert!(
            program.strings.iter().any(|s| s == lit),
            "literal {lit:?} missing from pool: {:?}",
            program.strings
        );
    }
    // dedup: "hello" appears exactly once in the pool
    assert_eq!(program.strings.iter().filter(|s| *s == "hello").count(), 1);
    VerifiedRevision::new(program).expect("typed-boundary SIR must pass the verifier");
}

#[test]
fn test_blocks_and_comptime_strings_verify_as_one_revision() {
    let src = r#"
        test "typed boundary" {
            let v = "inside test"
            assert(v == "inside test")
        }
        fn main() -> int {
            let k = "outside"
            print(k)
            return 0
        }
    "#;
    let program = sir(src);
    assert!(program.strings.iter().any(|s| s == "outside"));
    VerifiedRevision::new(program).expect("test-block SIR must verify");
}

#[test]
fn many_locals_across_scopes_keep_checked_indices_in_range() {
    let mut body = String::new();
    for i in 0..40 {
        body.push_str(&format!("    let v{i} = {i}\n"));
    }
    body.push_str("    let mut acc = 0\n");
    for i in 0..40 {
        body.push_str(&format!("    acc = acc + v{i}\n"));
    }
    let src = format!("fn main() -> int {{\n{body}    return acc\n}}\n");
    let program = sir(&src);
    let main = program
        .funcs
        .iter()
        .find(|f| f.name == "main")
        .expect("main present");
    assert!(main.locals.len() >= 41, "expected >= 41 locals, got {}", main.locals.len());
    VerifiedRevision::new(program).expect("all slot indices in range");
}

// ---- S3b: string-pool owner (public API) ----

use golda::typed_ids::StringPool;

#[test]
fn pool_intern_dedups_and_resolves_only_published_text() {
    let mut pool = StringPool::new();
    let a = pool.intern("alpha".into());
    let b = pool.intern("alpha".into());
    assert_eq!(a, b);
    assert_eq!(pool.len(), 1);
    assert_eq!(pool.resolve(a).unwrap(), "alpha");
    assert_eq!(pool.snapshot(), vec!["alpha".to_string()]);
}

#[test]
fn pool_pending_push_is_not_deduplicated_and_publishes_in_order() {
    let mut pool = StringPool::new();
    let first = pool.intern("x".into());
    let dup = pool.push_pending("x".into());
    assert_ne!(first, dup, "push_pending appends without dedup, as the program pool always did");
    assert_eq!(pool.index_of(dup).unwrap(), 1);
    assert!(pool.resolve(dup).is_err(), "pending entry is invisible to text reads");
    pool.publish();
    assert_eq!(pool.resolve(dup).unwrap(), "x");
    assert_eq!(pool.into_vec(), vec!["x".to_string(), "x".to_string()]);
}

#[test]
fn pool_foreign_handle_refused_with_e0920() {
    let mut mine = StringPool::new();
    let theirs = StringPool::new();
    let r = mine.intern("m".into());
    let err = theirs.index_of(r).unwrap_err();
    assert_eq!(err.code(), "E0920");
}

#[test]
fn pool_index_beyond_entries_refused_with_e0922_on_boundary() {
    let pool = StringPool::from_published(vec!["only".into()]);
    let err = pool.adopt(3).unwrap_err();
    assert_eq!(err.code(), "E0922");
    assert_eq!(pool.resolve_index(0).unwrap(), "only");
}

#[test]
fn pool_from_published_round_trips_sir_vector() {
    let sir = vec!["a".to_string(), "b".to_string(), "a".to_string()];
    let pool = StringPool::from_published(sir.clone());
    assert_eq!(pool.len(), 3);
    assert_eq!(pool.snapshot(), sir);
    assert_eq!(pool.into_vec(), sir);
}

// ---- S5: slot table of one specialization (public API) ----

use golda::typed_ids::SlotTable;

#[test]
fn slot_table_adopts_inside_and_refuses_outside_with_e0922() {
    let t = SlotTable::new(3);
    assert_eq!(t.len(), 3);
    let id = t.adopt(2).expect("inside table");
    assert_eq!(t.index_of(id).unwrap(), 2);
    assert_eq!(t.adopt(3).unwrap_err().code(), "E0922");
}

#[test]
fn slot_table_refuses_foreign_handle_with_e0920() {
    let mine = SlotTable::new(4);
    let theirs = SlotTable::new(4);
    let id = mine.adopt(1).unwrap();
    assert_eq!(theirs.index_of(id).unwrap_err().code(), "E0920");
    assert_eq!(mine.index_of(id).unwrap(), 1);
}

#[test]
fn slot_table_handles_are_copy_and_compare_by_owner_and_index() {
    let t = SlotTable::new(2);
    let a = t.adopt(0).unwrap();
    let b = a; // Copy
    assert_eq!(a, b);
    assert_ne!(a, t.adopt(1).unwrap());
    assert!(SlotTable::new(0).is_empty());
}
