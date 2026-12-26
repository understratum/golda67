//! Owner-pending resource budgets for external inputs.
//!
//! The values in this module are the proposed defaults from the coordinator.
//! They are intentionally centralized so the owner can approve or change the
//! complete set without scattering numeric limits through the compiler.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

pub const MIB: u64 = 1024 * 1024;

// Source and import ingestion. Import depth counts imported edges; the entry
// module is depth zero. Module count includes the entry module.
pub const GLD_FILE_MAX_BYTES: u64 = 16 * MIB;
pub const IMPORT_AGGREGATE_MAX_BYTES: u64 = 64 * MIB;
pub const IMPORT_MAX_MODULES: usize = 1024;
pub const IMPORT_MAX_DEPTH: usize = 64;

// Compile-time embedded inputs. EMBED_BYTES_MAX_BYTES is the existing B1
// limit and must remain 1 MiB.
pub const EMBED_STR_MAX_BYTES: u64 = MIB;
pub const EMBED_BYTES_MAX_BYTES: u64 = MIB;
pub const EMBED_BYTES_LIMIT_ERROR: &str =
    "@embed_bytes exceeds the 1 MiB compile-time limit";

// PGO and command-line input.
pub const PGO_PROFILE_MAX_BYTES: u64 = 16 * MIB;
pub const FUZZER_DEFAULT_PROGRAMS: usize = 64;
pub const FUZZER_MAX_PROGRAMS: usize = 100_000;
pub const CLI_ARGS_MAX_BYTES: u64 = MIB;

// Host metadata and compiled-program execution.
pub const CPUINFO_MAX_BYTES: u64 = MIB;
pub const COMPILED_PROGRAM_TIMEOUT_SECS: u64 = 60;
pub const COMPILED_PROGRAM_OUTPUT_MAX_BYTES: u64 = 16 * MIB;

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    TooLarge,
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Read at most `max_bytes + 1` bytes after checking metadata. The opener is
/// invoked only after the metadata check, which makes the no-read guarantee
/// testable without relying on a particular filesystem.
fn read_bytes_with_metadata<R, F>(
    max_bytes: u64,
    metadata_len: u64,
    open: F,
) -> Result<Vec<u8>, ReadError>
where
    R: Read,
    F: FnOnce() -> io::Result<R>,
{
    if metadata_len > max_bytes {
        return Err(ReadError::TooLarge);
    }

    let file = open().map_err(ReadError::Io)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(ReadError::Io)?;
    if bytes.len() as u64 > max_bytes {
        // Metadata may be stale or describe a non-regular file.
        return Err(ReadError::TooLarge);
    }
    Ok(bytes)
}

/// Read a file with metadata-first and bounded-content checks.
pub fn read_bytes(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ReadError> {
    let metadata = fs::metadata(path).map_err(ReadError::Io)?;
    read_bytes_with_metadata(max_bytes, metadata.len(), || fs::File::open(path))
}

/// Read a UTF-8 file with the same metadata-first and bounded-content checks.
pub fn read_string(path: &Path, max_bytes: u64) -> Result<String, ReadError> {
    let bytes = read_bytes(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|error| {
        ReadError::Io(io::Error::new(io::ErrorKind::InvalidData, error))
    })
}

/// Read an environment string without first allocating an unbounded UTF-8
/// String. `var_os` is checked by its platform string length before conversion.
pub fn read_env_string(name: &str, max_bytes: u64) -> Result<Option<String>, ReadError> {
    let Some(value) = std::env::var_os(name) else {
        return Ok(None);
    };
    if value.as_os_str().len() as u64 > max_bytes {
        return Err(ReadError::TooLarge);
    }
    value
        .into_string()
        .map(Some)
        .map_err(|error| {
            ReadError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("environment variable `{name}` is not valid UTF-8: {}", error.to_string_lossy()),
            ))
        })
}

fn checked_cli_total(total: u64, arg_len: usize, max_bytes: u64) -> Result<u64, String> {
    let next = total
        .checked_add(arg_len as u64)
        .ok_or_else(|| "CLI arguments size overflow".to_string())?;
    if next > max_bytes {
        return Err(format!(
            "CLI arguments exceed the {max_bytes} byte limit"
        ));
    }
    Ok(next)
}

// Derive a count bound from the existing byte budget instead of introducing
// another owner-pending numeric figure. Every argument consumes one unit of
// the count budget, including an empty argument.
fn cli_count_limit(max_bytes: u64) -> usize {
    usize::try_from(max_bytes).unwrap_or(usize::MAX)
}

fn check_cli_count(count: usize, max_bytes: u64) -> Result<(), String> {
    let limit = cli_count_limit(max_bytes);
    if count > limit {
        return Err(format!(
            "CLI argument count exceeds the {limit} argument limit"
        ));
    }
    Ok(())
}

/// Validate an already collected argument slice. The CLI collector uses the
/// same accounting incrementally so it never retains an oversized argument
/// list before this check.
pub fn validate_cli_args(args: &[String], max_bytes: u64) -> Result<(), String> {
    check_cli_count(args.len(), max_bytes)?;
    let mut total = 0u64;
    for arg in args {
        total = checked_cli_total(total, arg.len(), max_bytes)?;
    }
    Ok(())
}

/// Incremental CLI argument collector. A rejected argument is not retained.
pub struct CliArgs {
    values: Vec<String>,
    bytes: u64,
    max_bytes: u64,
}

impl CliArgs {
    pub fn new(max_bytes: u64) -> Self {
        Self {
            values: Vec::new(),
            bytes: 0,
            max_bytes,
        }
    }

    pub fn push(&mut self, arg: String) -> Result<(), String> {
        if self.values.len() >= cli_count_limit(self.max_bytes) {
            return Err(format!(
                "CLI argument count exceeds the {} argument limit",
                cli_count_limit(self.max_bytes)
            ));
        }
        self.bytes = checked_cli_total(self.bytes, arg.len(), self.max_bytes)?;
        self.values.push(arg);
        Ok(())
    }

    /// Push an OS argument after checking its length, avoiding an unbounded
    /// UTF-8 allocation for an oversized argument.
    pub fn push_os(&mut self, arg: std::ffi::OsString) -> Result<(), String> {
        if self.values.len() >= cli_count_limit(self.max_bytes) {
            return Err(format!(
                "CLI argument count exceeds the {} argument limit",
                cli_count_limit(self.max_bytes)
            ));
        }
        let len = arg.as_os_str().len() as u64;
        let next = self
            .bytes
            .checked_add(len)
            .ok_or_else(|| "CLI arguments size overflow".to_string())?;
        if next > self.max_bytes {
            return Err(format!(
                "CLI arguments exceed the {} byte limit",
                self.max_bytes
            ));
        }
        let arg = arg.into_string().map_err(|_| {
            "CLI arguments must be valid UTF-8".to_string()
        })?;
        self.bytes = next;
        self.values.push(arg);
        Ok(())
    }

    pub fn into_inner(self) -> Vec<String> {
        self.values
    }
}

pub fn validate_fuzzer_count(count: usize) -> Result<(), String> {
    if count > FUZZER_MAX_PROGRAMS {
        return Err(format!(
            "fuzz count {count} exceeds the {FUZZER_MAX_PROGRAMS} program limit"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(label: &str, len: u64) -> Self {
            let path = std::env::temp_dir().join(format!(
                "golda_input_budget_{label}_{}_{}",
                std::process::id(),
                NEXT_FILE.fetch_add(1, Ordering::Relaxed)
            ));
            let file = fs::File::create(&path).unwrap();
            file.set_len(len).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    struct PanicReader;

    impl Read for PanicReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            panic!("oversized input was read")
        }
    }

    #[test]
    fn text_file_boundaries_are_enforced_at_owner_values() {
        for (label, max_bytes) in [
            ("gld", GLD_FILE_MAX_BYTES),
            ("embed_str", EMBED_STR_MAX_BYTES),
            ("pgo", PGO_PROFILE_MAX_BYTES),
            ("cpuinfo", CPUINFO_MAX_BYTES),
        ] {
            let exact = TempFile::new(label, max_bytes);
            let text = read_string(exact.path(), max_bytes).unwrap();
            assert_eq!(text.len() as u64, max_bytes, "{label}");
            drop(text);

            let over = TempFile::new(label, max_bytes + 1);
            assert!(
                matches!(read_string(over.path(), max_bytes), Err(ReadError::TooLarge)),
                "{label}"
            );
        }
    }

    #[test]
    fn oversized_metadata_is_rejected_before_open_or_read() {
        let result = read_bytes_with_metadata(4, 5, || -> io::Result<PanicReader> {
            panic!("oversized file was opened")
        });
        assert!(matches!(result, Err(ReadError::TooLarge)));
    }

    #[test]
    fn stale_metadata_cannot_bypass_the_content_limit() {
        let result = read_bytes_with_metadata(4, 4, || {
            Ok(io::Cursor::new(vec![0u8; 5]))
        });
        assert!(matches!(result, Err(ReadError::TooLarge)));
    }

    #[test]
    fn cli_argument_boundaries_are_checked_before_retention() {
        let exact = vec!["x".repeat(CLI_ARGS_MAX_BYTES as usize)];
        validate_cli_args(&exact, CLI_ARGS_MAX_BYTES).unwrap();

        let over = vec!["x".repeat(CLI_ARGS_MAX_BYTES as usize + 1)];
        assert!(validate_cli_args(&over, CLI_ARGS_MAX_BYTES).is_err());

        let mut args = CliArgs::new(CLI_ARGS_MAX_BYTES);
        assert!(args.push(over[0].clone()).is_err());
        assert!(args.into_inner().is_empty());

        let mut counted = CliArgs::new(2);
        counted.push(String::new()).unwrap();
        counted.push(String::new()).unwrap();
        assert!(counted.push(String::new()).is_err());
        assert_eq!(counted.into_inner().len(), 2);
        assert!(validate_cli_args(&vec![String::new(); 3], 2).is_err());

        let mut os_args = CliArgs::new(4);
        os_args.push_os("ab".into()).unwrap();
        os_args.push_os("cd".into()).unwrap();
        assert!(os_args.push_os("e".into()).is_err());
        assert_eq!(os_args.into_inner(), vec!["ab", "cd"]);
    }

    #[test]
    fn fuzzer_hard_cap_boundaries_do_not_run_the_fuzzer() {
        validate_fuzzer_count(FUZZER_MAX_PROGRAMS).unwrap();
        assert!(validate_fuzzer_count(FUZZER_MAX_PROGRAMS + 1).is_err());
        assert_eq!(FUZZER_DEFAULT_PROGRAMS, 64);
    }
}
