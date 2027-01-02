#![forbid(unsafe_code)]
//! Native harness for the transitional Golda R2 maps and sets.

use golda::{
    ast::{OptTier, TargetOs},
    cpu::CpuFeatures,
};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

#[test]
fn map_and_set_handles_are_nominal() {
    let source = r#"
struct MapHandle { owner_id: int, revision: int, index: int }
struct SetHandle { owner_id: int, revision: int, index: int }
fn take_set(handle: SetHandle) -> int { return handle.index }
fn main() -> int {
    let map = MapHandle::{owner_id: 1, revision: 0, index: 0}
    return take_set(map)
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
        .expect("MapHandle must not type-check as SetHandle");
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
                "golda_maps_sets_{}_{}",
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
    fn golda_maps_sets_suite_passes_at_every_optimization_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let input = root.join("selfhost/core/maps_sets.gld");
        let temp = Temp::new();
        for tier in TIERS {
            let output = temp.0.join(format!("maps_sets_{tier:?}"));
            golda::compile_tests_file_to_path(
                &input,
                &output,
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|error| panic!("compile maps/sets at {tier:?}: {error}"));
            let result = crate::spawn::output_executable(&output);
            let stdout = String::from_utf8_lossy(&result.stdout);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert_eq!(
                result.status.code(),
                Some(0),
                "tier {tier:?}\nstdout={stdout}\nstderr={stderr}"
            );
            assert!(
                stdout.contains("32 passed; 0 failed"),
                "tier {tier:?}\nstdout={stdout}\nstderr={stderr}"
            );
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
