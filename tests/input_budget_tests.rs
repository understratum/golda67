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
