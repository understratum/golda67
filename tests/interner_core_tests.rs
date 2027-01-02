#![forbid(unsafe_code)]
//! Native harness for the byte-builder-backed Golda R2/A3 string interner.

use golda::{
    ast::{OptTier, TargetOs},
    cpu::CpuFeatures,
};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

#[test]
fn nominal_id_is_not_interchangeable_with_another_struct() {
    let source = r#"
struct Id { owner_id: int, epoch: int, index: int }
struct OtherId { owner_id: int, epoch: int, index: int }
fn take_id(id: Id) -> int { return id.index }
fn main() -> int {
    let other = OtherId::{owner_id: 1, epoch: 1, index: 2}
    return take_id(other)
}
"#;
    for tier in TIERS {
        let error = golda::compile_source_with_options(
            source,
            TargetOs::LinuxX86_64,
            CpuFeatures::baseline(),
            tier,
            None,
        )
        .err()
        .expect("OtherId must not type-check as Id");
        assert_eq!(error.code, "E0100", "tier {tier:?}: {error:?}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "golda_interner_{}_{}",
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

    #[test]
    fn golda_interner_suite_passes_at_every_optimization_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let input = root.join("selfhost/core/interner.gld");
        let temp = Temp::new();
        for tier in TIERS {
            let output = temp.0.join(format!("interner_{tier:?}"));
            golda::compile_tests_file_to_path(
                &input,
                &output,
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|error| panic!("compile interner at {tier:?}: {error}"));
            let result = crate::spawn::output_executable(&output);
            let stdout = String::from_utf8_lossy(&result.stdout);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert_eq!(
                result.status.code(),
                Some(0),
                "tier {tier:?}\nstdout={stdout}\nstderr={stderr}"
            );
            assert!(
                stdout.contains("11 passed; 0 failed"),
                "tier {tier:?}\nstdout={stdout}\nstderr={stderr}"
            );
        }
    }

    #[test]
    fn import_aware_translation_validation_at_every_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let input = root.join("selfhost/core/interner.gld");
        let baseline = golda::compile_file_with_options(
            &input,
            TargetOs::LinuxX86_64,
            CpuFeatures::baseline(),
            OptTier::O0,
            None,
        )
        .unwrap_or_else(|error| panic!("import-aware O0 compile: {error}"));
        for tier in TIERS {
            let artifact = golda::compile_file_with_options(
                &input,
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|error| panic!("import-aware compile at {tier:?}: {error}"));
            let validated = golda::trust::validate_translation_equivalence(
                &baseline.program,
                &artifact.program,
            )
            .unwrap_or_else(|error| panic!("translation validation at {tier:?}: {error}"));
            assert!(validated <= 1, "unexpected validated case count at {tier:?}: {validated}");
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "support/interner_seeded.rs"]
mod interner_seeded;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn seeded_rust_model_matches_native_interner_at_every_tier() {
    interner_seeded::run_all();
}

#[path = "support/spawn.rs"]
mod spawn;
