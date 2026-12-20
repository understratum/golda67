#![forbid(unsafe_code)]

#[test]
fn every_exported_os_function_has_an_explicit_contract() {
    let document = include_str!("../docs/LINUX_WRAPPER_CONTRACTS.md");
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in os.exported_fns {
        assert!(document.contains(&format!("`{name}`")), "missing contract for std.os.{name}");
    }
    for name in ["map_pages", "protect_pages", "unmap_pages", "mapped_len", "mapped_read", "mapped_write"] {
        assert!(document.contains(&format!("`{name}`")), "missing contract for std.mem.{name}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn injected_eintr_checks_restart_and_no_restart_contracts_all_tiers() {
    use golda::ast::{OptTier, TargetOs};
    use std::{io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}, sync::atomic::{AtomicU64, Ordering}};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let source = r#"
fn main() -> int {
    let mut input: [u8; 1] = [u8(0)]
    match std.os.read_some(0, &mut input, 0, 1) {
        Err(_) => return 10,
        Ok(count) => assert(count == 1 and input[0] == u8(81)),
    }
    let message: [u8; 1] = [u8(90)]
    match std.os.write_some(1, &message, 0, 1) {
        Err(_) => return 11,
        Ok(count) => assert(count == 1),
    }
    match std.os.poll_one(0, PollInterest::Readable, 0) {
        Err(error) => assert(error == -4),
        Ok(_) => return 12,
    }
    match std.os.close(0) {
        Err(error) => assert(error == -4),
        Ok(_) => return 13,
    }
    return 0
}
"#;
    let temp = std::env::temp_dir().join(format!("golda-eintr-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir(&temp).unwrap();
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = temp.join(format!("exe-{tier:?}"));
        let report = temp.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_eintr_fault.py"))
            .arg(&report).arg(&exe)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"Q").unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={}", output.stdout, String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"Z");
        let stats = std::fs::read_to_string(&report).unwrap();
        assert!(stats.contains("\"calls\": {\"read\": 2, \"write\": 2, \"close\": 1, \"ppoll\": 1}"), "{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"read\": 1, \"write\": 1, \"close\": 1, \"ppoll\": 1}"), "{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(temp).unwrap();
}
