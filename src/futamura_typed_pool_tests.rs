//! Site-level tests for the Futamura string-pool path (P3 S3b).
//! Included from `futamura.rs` as a child module, so it can reach the
//! private specialization and scalar-fact helpers.

use super::*;
use crate::typed_ids::{RemapError, StringPool};

/// Interpreter `f` taking a static string and a dynamic int. `len(s)` on a
/// `str` lowers to `StdFn::StrLen`.
fn interp_f() -> SirFunc {
    let src = "fn f(s: str, x: int) -> int { return x + len(s) } fn main() -> int { return f(\"abc\", 1) }";
    let p = crate::compile_to_sir_with_tier(src, crate::ast::OptTier::O0).expect("interp compiles");
    p.funcs
        .into_iter()
        .find(|f| f.name == "f")
        .expect("interp `f` present")
}

#[test]
fn interned_static_string_is_pending_during_specialization_and_published_after() {
    let interp = interp_f();
    let mut pool = StringPool::new();
    let mut report = SuperoptReport::default();
    let spec = futamura_project_1(
        &interp,
        &[true, false],
        "f_probe".into(),
        &[StaticVal::Str("futa-probe".into())],
        &mut pool,
        &mut report,
    );
    // Published exactly once, at the end of specialization.
    assert_eq!(pool.len(), 1);
    assert_eq!(pool.resolve_index(0).unwrap(), "futa-probe");
    // Pending during specialization, so `len` was NOT folded to 10 (old
    // behaviour: the program pool was flushed only after `peval`). The
    // residual refers to the string by its SIR index instead.
    let body = format!("{:?}", spec.body);
    assert!(!body.contains("Int(10)"), "pending string must not fold: {body}");
    assert!(body.contains("StrId(0)"), "residual must reference the interned index: {body}");
}

#[test]
fn pending_handles_are_refused_for_text_reads_but_adoptable_as_indices() {
    let mut pool = StringPool::new();
    let r = pool.push_pending("p".into());
    // text reads require publication
    assert!(matches!(pool.resolve(r), Err(RemapError::OutOfRange { index: 0, len: 0 })));
    assert!(matches!(pool.resolve_index(0), Err(RemapError::OutOfRange { index: 0, len: 0 })));
    // the index itself is valid SIR and can be adopted and emitted
    assert_eq!(pool.index_of(r), Ok(0));
    assert_eq!(pool.adopt(0), Ok(r));
    pool.publish();
    assert_eq!(pool.resolve(r).unwrap(), "p");
}

#[test]
fn foreign_pool_handle_is_refused_on_the_futamura_emission_path() {
    let mut a = StringPool::new();
    let b = StringPool::new();
    let r = a.push_pending("x".into());
    assert!(matches!(b.index_of(r), Err(RemapError::ForeignOwner { .. })));
}

#[test]
#[should_panic(expected = "E0922")]
fn out_of_range_sir_string_index_is_refused_when_recording_scalar_facts() {
    let pool = StringPool::new();
    let mut env = MixEnv::new(Rc::new(SlotTable::new(4)));
    // SIR carries index 99 but the pool has no entries: a checked-remap
    // refusal (E0922) at the boundary, not a silent dangling reference.
    record_scalar_fact(0, &SirExpr::StrId(99), &mut env, &pool);
}

#[test]
fn recorded_scalar_fact_resolves_back_to_the_same_sir_index() {
    let mut pool = StringPool::new();
    let r = pool.intern("kept".into());
    let idx = pool.index_of(r).unwrap();
    let mut env = MixEnv::new(Rc::new(SlotTable::new(4)));
    record_scalar_fact(3, &SirExpr::StrId(idx), &mut env, &pool);
    let got = env.str_of(3).expect("fact recorded");
    assert_eq!(pool.index_of(got).unwrap(), idx);
    assert_eq!(pool.resolve(got).unwrap(), "kept");
}

// ---- S5: MixEnv boundary ----

#[test]
fn mixenv_reads_outside_the_table_are_absent_not_errors() {
    let env = MixEnv::new(Rc::new(SlotTable::new(2)));
    assert_eq!(env.int(7), None);
    assert!(!env.has_arr(7));
    assert_eq!(env.str_of(9), None);
}

#[test]
#[should_panic(expected = "E0922")]
fn mixenv_write_outside_the_table_is_refused_with_e0922() {
    let mut env = MixEnv::new(Rc::new(SlotTable::new(2)));
    env.set_int(5, 1);
}

#[test]
fn mixenv_forks_share_one_table_and_keep_independent_facts() {
    let mut parent = MixEnv::new(Rc::new(SlotTable::new(3)));
    parent.set_int(1, 10);
    let mut child = parent.clone();
    child.set_int(1, 20);
    child.set_bool(2, true);
    assert_eq!(parent.int(1), Some(10), "fork writes must not leak into the parent");
    assert_eq!(child.int(1), Some(20));
    assert_eq!(parent.bool_of(2), None);
    assert_eq!(child.bool_of(2), Some(true));
    let mut keys = child.int_slots();
    keys.sort();
    assert_eq!(keys, vec![1]);
}

#[test]
fn mixenv_keys_egress_to_sir_indices_and_invalidate_removes_all_kinds() {
    let mut env = MixEnv::new(Rc::new(SlotTable::new(4)));
    env.set_int(2, 5);
    env.set_arr(2, vec![1, 2]);
    env.invalidate(2);
    assert_eq!(env.int(2), None);
    assert!(!env.has_arr(2));
    env.set_int(3, 9);
    assert_eq!(env.int_slots(), vec![3]);
}

#[test]
fn mixenv_foreign_table_handle_is_refused_with_e0920() {
    let other = SlotTable::new(4);
    let foreign = other.adopt(1).unwrap();
    let env = MixEnv::new(Rc::new(SlotTable::new(4)));
    assert_eq!(env.table.index_of(foreign).unwrap_err().code(), "E0920");
}
