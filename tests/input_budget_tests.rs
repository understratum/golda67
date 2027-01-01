#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "golda_input_budget_{}_{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn check_bundles_local_imports_at_every_tier() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = root.join("selfhost/r0/fixtures/module_import.gld");
    for tier in ["O0", "O1", "O2", "O3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_golda"))
            .current_dir(&root)
            .arg("check")
            .arg("--no-color")
            .arg(format!("-{tier}"))
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(0),
            "tier {tier}\nstdout:\n{}\nstderr:\n{stderr}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    let dir = TempDir::new();
    let nested = dir.0.join("hyphen-dir");
    std::fs::create_dir(&nested).unwrap();
    let helper = nested.join("helper.gld");
    std::fs::write(&helper, "fn helper() -> int { return 7 }\n").unwrap();
    let entry = dir.0.join("absolute.gld");
    std::fs::write(
        &entry,
        format!(
            "import \"{}\"\nfn main() -> int {{ return helper() }}\n",
            helper.display()
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .current_dir(&root)
        .arg("check")
        .arg("--no-color")
        .arg("-O0")
        .arg(&entry)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "absolute hyphenated import\nstdout:\n{}\nstderr:\n{stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn oversized_embed_bytes_is_a_cli_diagnostic_not_a_panic() {
    let dir = TempDir::new();
    let embedded = dir.0.join("oversized.bin");
    let file = std::fs::File::create(&embedded).unwrap();
    file.set_len(1_048_576 + 1).unwrap();

    let shown = embedded.to_string_lossy().replace('\\', "\\\\");
    let source = dir.0.join("input.gld");
    std::fs::write(
        &source,
        format!(
            "fn main() -> int {{ let data = @embed_bytes(\"{shown}\")\n assert(@array_len(data) == 1048577)\n return 0 }}\n"
        ),
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("check")
        .arg("--no-color")
        .arg(&source)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("E0404"), "stderr:\n{stderr}");
    assert!(
        stderr.contains("@embed_bytes exceeds the 1 MiB compile-time limit"),
        "stderr:\n{stderr}"
    );
    assert!(!stderr.contains("panicked"), "stderr:\n{stderr}");
}

#[test]
fn oversized_source_and_pgo_inputs_are_cli_diagnostics() {
    let dir = TempDir::new();
    let source = dir.0.join("input.gld");
    std::fs::write(&source, "fn main() -> int { return 0 }\n").unwrap();

    let oversized_source = dir.0.join("oversized.gld");
    let file = std::fs::File::create(&oversized_source).unwrap();
    file.set_len(golda::input_budgets::GLD_FILE_MAX_BYTES + 1)
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("check")
        .arg("--no-color")
        .arg(&oversized_source)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("byte limit"), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked"), "stderr:\n{stderr}");

    let profile = dir.0.join("oversized.gldprof");
    let file = std::fs::File::create(&profile).unwrap();
    file.set_len(golda::input_budgets::PGO_PROFILE_MAX_BYTES + 1)
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("build")
        .arg("--no-color")
        .arg("--pgo")
        .arg(&profile)
        .arg(&source)
        .arg("-o")
        .arg(dir.0.join("output"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("PGO profile"), "stderr:\n{stderr}");
    assert!(stderr.contains("byte limit"), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked"), "stderr:\n{stderr}");
}

#[test]
fn oversized_embed_str_is_a_cli_diagnostic() {
    let dir = TempDir::new();
    let embedded = dir.0.join("oversized.txt");
    let file = std::fs::File::create(&embedded).unwrap();
    file.set_len(golda::input_budgets::EMBED_STR_MAX_BYTES + 1)
        .unwrap();
    let source = dir.0.join("input.gld");
    std::fs::write(
        &source,
        "fn main() -> int { return @size_of(@embed_str(\"oversized.txt\")) }\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .current_dir(&dir.0)
        .arg("check")
        .arg("--no-color")
        .arg("input.gld")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("E0405"), "stderr:\n{stderr}");
    assert!(stderr.contains("byte limit"), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked"), "stderr:\n{stderr}");
}

#[test]
fn fuzzer_over_cap_is_rejected_before_execution() {
    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("fuzz")
        .arg((golda::input_budgets::FUZZER_MAX_PROGRAMS + 1).to_string())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("program limit"), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked"), "stderr:\n{stderr}");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn compiled_run_forwards_both_streams_and_nonzero_status() {
    let dir = TempDir::new();
    let source = dir.0.join("process.gld");
    std::fs::write(
        &source,
        "fn main() -> int {\n println(\"captured stdout\")\n eprintln(\"captured stderr\")\n return 7\n}\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("run")
        .arg("--no-color")
        .arg("-O0")
        .arg(&source)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"captured stdout\n");
    assert_eq!(output.stderr, b"captured stderr\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn compiled_test_forwards_program_output_streams() {
    let dir = TempDir::new();
    let source = dir.0.join("process_test.gld");
    std::fs::write(
        &source,
        "test \"streams\" {\n println(\"test stdout\")\n eprintln(\"test stderr\")\n}\nfn main() -> int { return 0 }\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_golda"))
        .arg("test")
        .arg("--no-color")
        .arg("-O0")
        .arg(&source)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("test stdout\n"), "stdout:\n{stdout}");
    assert!(stdout.contains("[PASS] streams"), "stdout:\n{stdout}");
    assert!(stderr.contains("test stderr\n"), "stderr:\n{stderr}");
}
