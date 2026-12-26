//! Site-level tests for the frontend typed-ID boundary (P3 slices S2–S3).
//! Included from `frontend.rs` as a child module, so it can reach the private
//! allocation and interning sites directly.

use super::*;
use crate::typed_ids::{Scope, SlotScope, StrScope};

fn compiler() -> SinglePassCompiler {
    SinglePassCompiler::new("", TargetOs::LinuxX86_64)
}

fn code_of(r: Result<usize, Diagnostic>) -> &'static str {
    match r {
        Ok(v) => panic!("expected refusal, got index {v}"),
        Err(d) => d.code,
    }
}

#[test]
fn alloc_local_routes_through_typed_core_and_returns_checked_index() {
    let mut c = compiler();
    let a = c.alloc_local("a".into(), Type::int());
    let id = c.alloc_local_typed("b".into(), Type::Bool);
    assert_eq!(a, 0);
    assert_eq!(c.local_index(id), 1);
    assert_eq!(c.locals[1].name, "b");
    assert_eq!(c.resolve_local_id(id).unwrap(), 1);
}

#[test]
fn qword_count_is_preserved_through_the_typed_path() {
    let mut c = compiler();
    let s = c.alloc_local_typed("s".into(), Type::Str);
    assert_eq!(c.locals[c.local_index(s)].qword_count, 2);
}

#[test]
fn slot_handle_is_refused_after_pop_and_bump() {
    let mut c = compiler();
    let id = c.alloc_local_typed("t".into(), Type::Bool);
    c.locals.pop();
    c.slot_scope.bump(); // the frontend does this at every pop site
    assert_eq!(code_of(c.resolve_local_id(id).map(|_| 0)), "E0921");
    // the reused index in the new revision is a different, current handle
    let again = c.alloc_local_typed("t2".into(), Type::Bool);
    assert_eq!(again.index(), id.index());
    assert_eq!(c.resolve_local_id(again).unwrap(), id.index());
}

#[test]
fn slot_handle_from_foreign_compiler_is_refused() {
    let c = compiler();
    let other = SlotScope::new().mint::<crate::typed_ids::SlotKind>(0);
    assert_eq!(code_of(c.resolve_local_id(other).map(|_| 0)), "E0920");
}

#[test]
fn slot_index_beyond_table_is_refused() {
    let c = compiler();
    let far = c.slot_scope.mint::<crate::typed_ids::SlotKind>(5);
    assert_eq!(code_of(c.resolve_local_id(far).map(|_| 0)), "E0922");
}

#[test]
fn interning_dedups_and_returns_checked_pool_index() {
    let mut c = compiler();
    let r1 = c.intern_string_ref("hello".into());
    let r2 = c.intern_string_ref("world".into());
    let r3 = c.intern_string_ref("hello".into());
    assert_eq!(r1, r3, "same text must yield the same handle");
    assert_ne!(r1, r2);
    assert_eq!(c.str_index(r1), 0);
    assert_eq!(c.str_index(r2), 1);
    assert_eq!(c.strings[c.str_index(r2)], "world");
    // the usize boundary agrees with the typed core
    assert_eq!(c.intern_string("world".into()), 1);
}

#[test]
fn string_handle_from_foreign_pool_is_refused() {
    let c = compiler();
    let other: crate::typed_ids::StrRef = StrScope::new().mint(0);
    let got = c.str_scope.remap(other, c.strings.len());
    assert!(matches!(
        got,
        Err(crate::typed_ids::RemapError::ForeignOwner { .. })
    ));
}

#[test]
fn string_index_beyond_pool_is_refused() {
    let mut c = compiler();
    let _ = c.intern_string_ref("only".into());
    let far: crate::typed_ids::StrRef = c.str_scope.mint(7);
    let got = c.str_scope.remap(far, c.strings.len());
    assert_eq!(
        got,
        Err(crate::typed_ids::RemapError::OutOfRange { index: 7, len: 1 })
    );
}

#[test]
fn slot_and_string_scopes_are_independent_owners() {
    let c = compiler();
    assert_ne!(c.slot_scope.owner(), c.str_scope.owner());
    let _unused: Scope = Scope::new();
}
