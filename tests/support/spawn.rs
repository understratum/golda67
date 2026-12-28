#![allow(dead_code)]

use std::{
    path::Path,
    process::{Child, Command, ExitStatus, Output},
    thread,
    time::Duration,
};

/// Run a freshly written executable, retrying only the transient ETXTBSY
/// failure caused by a concurrent fork while the executable is still open.
pub fn run_executable(path: &Path) -> ExitStatus {
    retry(path, || Command::new(path).status())
}

/// Spawn a freshly written executable with the same ETXTBSY retry policy as
/// `run_executable`.
pub fn spawn_executable(path: &Path) -> Child {
    retry(path, || Command::new(path).spawn())
}

/// Run a freshly written executable and capture its output.
pub fn output_executable(path: &Path) -> Output {
    retry(path, || Command::new(path).output())
}

/// Build a command for a generated executable so callers can preserve stdio,
/// working-directory, and argument settings before using `output_command` or
/// `spawn_command`.
pub fn executable_command(path: &Path) -> Command {
    Command::new(path)
}

/// Run a configured generated executable and capture its output.
pub fn output_command(command: &mut Command, path: &Path) -> Output {
    retry(path, || command.output())
}

/// Spawn a configured generated executable.
pub fn spawn_command(command: &mut Command, path: &Path) -> Child {
    retry(path, || command.spawn())
}

fn retry<T, F>(path: &Path, mut operation: F) -> T
where
    F: FnMut() -> std::io::Result<T>,
{
    for attempt in 0..50 {
        match operation() {
            Ok(value) => return value,
            Err(error) if error.raw_os_error() == Some(26) && attempt < 49 => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("spawn {path:?}: {error}"),
        }
    }
    unreachable!()
}
