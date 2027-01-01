#![forbid(unsafe_code)]
//! Native R2 transitional-core tests.  These execute the real Golda entry file
//! and its relative imports; they are not a Rust reimplementation of Vec/builder.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use golda::{ast::{OptTier, TargetOs}, cpu::CpuFeatures};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::Output,
        sync::atomic::{AtomicU64, Ordering},
    };

    const TIERS: [OptTier; 2] = [OptTier::O0, OptTier::O2];
    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "golda_r2_core_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entry() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/core/native_tests.gld")
    }

    fn success(output: Output) {
        assert_eq!(
            output.status.code(),
            Some(0),
            "stdout={:?}, stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn embedded_tests_execute_real_imports_on_o0_and_o2() {
        let temp = Temp::new();
        for tier in TIERS {
            let output_path = temp.0.join(format!("embedded_{tier:?}"));
            golda::compile_tests_file_to_path(
                &entry(),
                &output_path,
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|error| panic!("{tier:?}: {error}"));
            let output = crate::spawn::output_executable(&output_path);
            success(output);
        }
    }

    #[test]
    fn entrypoint_executes_real_imports_on_o0_and_o2() {
        let temp = Temp::new();
        for tier in TIERS {
            let artifact = golda::compile_file_with_options(
                &entry(),
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|error| panic!("{tier:?}: {error}"));
            let output_path = temp.0.join(format!("entry_{tier:?}"));
            fs::write(&output_path, artifact.bytes).unwrap();
            fs::set_permissions(&output_path, fs::Permissions::from_mode(0o700)).unwrap();
            success(crate::spawn::output_executable(&output_path));
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
