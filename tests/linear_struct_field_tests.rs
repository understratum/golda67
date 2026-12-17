#![forbid(unsafe_code)]

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::{compile_source, compile_source_with_options, BuildArtifact};
use std::sync::atomic::{AtomicUsize, Ordering};

fn compile(src: &str) -> Result<BuildArtifact, golda::diag::Diagnostic> {
    compile_source(src, TargetOs::LinuxX86_64)
}

fn compile_at_tier(src: &str, tier: OptTier) -> Result<BuildArtifact, golda::diag::Diagnostic> {
    compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
}

fn expect_compile_error(src: &str, code: &str) {
    let error = match compile(src) {
        Ok(_) => panic!("source should be rejected with `{code}`"),
        Err(error) => error,
    };
    assert_eq!(error.code, code, "unexpected diagnostic: {}", error.title);
}

fn compile_and_run(src: &str, name: &str) -> i32 {
    compile_and_run_at_tier(src, name, OptTier::O2)
}

fn compile_and_run_at_tier(src: &str, name: &str, tier: OptTier) -> i32 {
    let artifact = compile_at_tier(src, tier).unwrap_or_else(|error| {
        panic!("unexpected compile error in `{name}` at {tier:?}: {}", error.title)
    });

    #[cfg(all(unix, target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "golda_linear_struct_{name}_{tier:?}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::write(&path, &artifact.bytes).expect("write test executable");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("make test executable runnable");
        let output = Command::new(&path)
            .output()
            .unwrap_or_else(|error| panic!("execute `{name}` at {tier:?}: {error}"));
        let _ = std::fs::remove_file(path);
        return output.status.code().unwrap_or(-1);
    }

    #[cfg(not(all(unix, target_arch = "x86_64")))]
    {
        let _ = (artifact, name, tier);
        0
    }
}

#[test]
fn nested_field_moves_preserve_siblings_and_scalar_fields() {
    let source = r#"
struct Inner { first: OwnedBuf, second: OwnedBuf, marker: int }
struct Outer { inner: Inner, result: int }

fn main() -> int {
    let first = alloc_buf(2)
    let second = alloc_buf(2)
    buf_write(second, 0, 40)
    let inner = Inner::{ first: first, second: second, marker: 1 }
    let outer = Outer::{ inner: inner, result: 1 }

    free_buf(outer.inner.first)
    let answer = buf_read(outer.inner.second, 0, 0)
        + outer.inner.marker
        + outer.result
    free_buf(outer.inner.second)
    return answer
}
"#;
    assert_eq!(compile_and_run(source, "nested_move"), 42);
}

#[test]
fn linear_struct_can_move_through_a_helper_and_sret_return() {
    let source = r#"
struct Inner { owner: OwnedBuf, inner_tag: int }
struct Box { inner: Inner, tag: int }

fn relay(value: Box) -> Box {
    return value
}

fn main() -> int {
    let owner = alloc_buf(2)
    buf_write(owner, 0, 35)
    let value = Box::{ inner: Inner::{ owner: owner, inner_tag: 3 }, tag: 4 }
    let returned = relay(value)
    let answer = buf_read(returned.inner.owner, 0, 0)
        + returned.inner.inner_tag
        + returned.tag
    free_buf(returned.inner.owner)
    return answer
}
"#;
    assert_eq!(compile_and_run(source, "helper_sret"), 42);
}

#[test]
fn helper_can_return_a_fresh_owner_inside_a_struct() {
    let source = r#"
struct Box { owner: OwnedBuf, tag: int }

fn make_box() -> Box {
    let owner = alloc_buf(2)
    buf_write(owner, 0, 35)
    return Box::{ owner: owner, tag: 7 }
}

fn main() -> int {
    let value = make_box()
    let answer = buf_read(value.owner, 0, 0) + value.tag
    free_buf(value.owner)
    return answer
}
"#;
    assert_eq!(compile_and_run(source, "fresh_owner_sret"), 42);
}

#[test]
fn allocator_owned_buffer_round_trips_through_nested_helper_sret() {
    let source = r#"
struct Inner { owner: OwnedBuf, inner_tag: int }
struct Box { inner: Inner, tag: int }

fn allocate_box(allocator: std.mem.Allocator, words: int, status: &mut [int]) -> Box {
    let owner = std.mem.allocate(allocator, words, status)
    return Box::{
        inner: Inner::{ owner: owner, inner_tag: 3 },
        tag: 4,
    }
}

fn relay(value: Box) -> Box {
    return value
}

fn main() -> int {
    let allocator = std.mem.system_allocator()
    let mut status: [int; 1] = [99]
    let allocated = allocate_box(allocator, 2, &mut status)
    assert(status[0] == 0)
    let returned = relay(allocated)
    assert(buf_len(returned.inner.owner) == 2)
    buf_write(returned.inner.owner, 0, 35)
    let answer = buf_read(returned.inner.owner, 0, 0)
        + returned.inner.inner_tag
        + returned.tag
        + status[0]
    free_buf(returned.inner.owner)

    let failed = relay(allocate_box(std.mem.failing_allocator(), 2, &mut status))
    assert(status[0] == -12)
    assert(buf_len(failed.inner.owner) == 0)
    free_buf(failed.inner.owner)
    return answer
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        assert_eq!(
            compile_and_run_at_tier(source, "allocator_nested_sret", tier),
            42,
            "allocator-owned nested SRET at {tier:?}"
        );
    }
}

#[test]
fn nested_field_assignment_reinitializes_only_after_all_old_owners_move() {
    let source = r#"
struct Inner { first: OwnedBuf, second: OwnedBuf, marker: int }
struct Outer { inner: Inner, result: int }

fn main() -> int {
    let first = alloc_buf(2)
    let second = alloc_buf(2)
    let mut outer = Outer::{
        inner: Inner::{ first: first, second: second, marker: 1 },
        result: 4,
    }
    free_buf(outer.inner.first)
    free_buf(outer.inner.second)

    let next_first = alloc_buf(2)
    let next_second = alloc_buf(2)
    buf_write(next_first, 0, 35)
    let replacement = Inner::{
        first: next_first,
        second: next_second,
        marker: 3,
    }
    outer.inner = replacement

    let answer = buf_read(outer.inner.first, 0, 0)
        + outer.inner.marker
        + outer.result
    free_buf(outer.inner.first)
    free_buf(outer.inner.second)
    return answer
}
"#;
    assert_eq!(compile_and_run(source, "nested_replace"), 42);
}

#[test]
fn overwriting_a_live_linear_field_is_rejected() {
    let source = r#"
struct Box { owner: OwnedBuf, tag: int }
fn main() -> int {
    let first = alloc_buf(2)
    let second = alloc_buf(2)
    let mut value = Box::{ owner: first, tag: 7 }
    value.owner = second
    free_buf(value.owner)
    return value.tag
}
"#;
    expect_compile_error(source, "E0202");
}

#[test]
fn aggregate_field_reinitialization_requires_all_old_owners_to_be_consumed() {
    let source = r#"
struct Inner { first: OwnedBuf, second: OwnedBuf, marker: int }
struct Outer { inner: Inner, result: int }
fn main() -> int {
    let first = alloc_buf(2)
    let second = alloc_buf(2)
    let mut outer = Outer::{
        inner: Inner::{ first: first, second: second, marker: 1 },
        result: 4,
    }
    free_buf(outer.inner.first)

    let next_first = alloc_buf(2)
    let next_second = alloc_buf(2)
    outer.inner = Inner::{
        first: next_first,
        second: next_second,
        marker: 3,
    }
    free_buf(outer.inner.first)
    free_buf(outer.inner.second)
    return 0
}
"#;
    expect_compile_error(source, "E0202");
}

#[test]
fn borrowed_field_alias_is_usable_until_owner_consumption_but_not_after() {
    let safe = r#"
struct Box { owner: OwnedBuf, tag: int }
fn main() -> int {
    let owner = alloc_buf(2)
    buf_write(owner, 0, 42)
    let value = Box::{ owner: owner, tag: 0 }
    let view: &mut [int] = buf_slice(value.owner, 2)
    let answer = view[0]
    free_buf(value.owner)
    return answer
}
"#;
    assert_eq!(compile_and_run(safe, "field_borrow"), 42);

    let dangling = r#"
struct Box { owner: OwnedBuf, tag: int }
fn main() -> int {
    let owner = alloc_buf(2)
    buf_write(owner, 0, 42)
    let value = Box::{ owner: owner, tag: 0 }
    let view: &mut [int] = buf_slice(value.owner, 2)
    free_buf(value.owner)
    return view[0]
}
"#;
    expect_compile_error(dangling, "E0901");

    let consumed_by_helper = r#"
struct Box { owner: OwnedBuf, tag: int }
fn destroy(value: Box) {
    free_buf(value.owner)
}
fn main() -> int {
    let owner = alloc_buf(2)
    buf_write(owner, 0, 42)
    let value = Box::{ owner: owner, tag: 0 }
    let view: &mut [int] = buf_slice(value.owner, 2)
    destroy(value)
    return view[0]
}
"#;
    expect_compile_error(consumed_by_helper, "E0901");
}

#[test]
fn ownership_state_must_agree_across_if_branches() {
    let one_branch = r#"
struct Box { owner: OwnedBuf, tag: int }
fn main() -> int {
    let owner = alloc_buf(2)
    let value = Box::{ owner: owner, tag: 7 }
    if black_box(true) {
        free_buf(value.owner)
    }
    return value.tag
}
"#;
    expect_compile_error(one_branch, "E0203");

    let both_branches = r#"
struct Box { owner: OwnedBuf, tag: int }
fn main() -> int {
    let owner = alloc_buf(2)
    let value = Box::{ owner: owner, tag: 7 }
    if black_box(true) {
        free_buf(value.owner)
    } else {
        free_buf(value.owner)
    }
    return value.tag + 35
}
"#;
    assert_eq!(compile_and_run(both_branches, "branch_join"), 42);
}

#[test]
fn partially_moved_aggregate_cannot_be_passed_as_a_whole() {
    let source = r#"
struct Pair { first: OwnedBuf, second: OwnedBuf }
fn relay(value: Pair) -> Pair { return value }
fn main() -> int {
    let first = alloc_buf(2)
    let second = alloc_buf(2)
    let value = Pair::{ first: first, second: second }
    free_buf(value.first)
    let moved = relay(value)
    free_buf(moved.second)
    return 0
}
"#;
    expect_compile_error(source, "E0201");
}
