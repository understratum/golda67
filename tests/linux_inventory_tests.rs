#![forbid(unsafe_code)]

#[test]
fn linux_syscall_inventory_is_current_and_consistent() {
    let status = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/linux_syscall_inventory_test.py"))
        .status()
        .expect("python3 is needed for the Linux inventory regression test");
    assert!(status.success(), "Linux inventory regression test failed");
}
