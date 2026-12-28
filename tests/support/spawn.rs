#![allow(dead_code)]

use std::{
    path::Path,
    process::{Child, Command, ExitStatus, Output},
    thread,
    time::Duration,
};

/// Access a standard command while allowing configured command chains to be
/// passed directly to the retrying helpers below.
pub trait CommandAccess {
    fn as_command(&mut self) -> &mut Command;
}

impl CommandAccess for Command {
    fn as_command(&mut self) -> &mut Command {
        self
    }
}

impl CommandAccess for &mut Command {
    fn as_command(&mut self) -> &mut Command {
        &mut **self
    }
}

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
pub fn output_command<C: CommandAccess>(mut command: C, path: &Path) -> Output {
    retry(path, || command.as_command().output())
}

/// Spawn a configured generated executable.
pub fn spawn_command<C: CommandAccess>(mut command: C, path: &Path) -> Child {
    retry(path, || command.as_command().spawn())
}

/// Run a configured generated executable without capturing its output.
pub fn status_command<C: CommandAccess>(mut command: C, path: &Path) -> ExitStatus {
    retry(path, || command.as_command().status())
}

/// Result-returning counterpart to `output_command`, preserving the caller's
/// existing `Result` handling after the bounded retry.
pub fn try_output_command<C: CommandAccess>(
    mut command: C,
    path: &Path,
) -> std::io::Result<Output> {
    retry_result(path, || command.as_command().output())
}

/// Result-returning counterpart to `spawn_command`.
pub fn try_spawn_command<C: CommandAccess>(
    mut command: C,
    path: &Path,
) -> std::io::Result<Child> {
    retry_result(path, || command.as_command().spawn())
}

/// Result-returning counterpart to `status_command`.
pub fn try_status_command<C: CommandAccess>(
    mut command: C,
    path: &Path,
) -> std::io::Result<ExitStatus> {
    retry_result(path, || command.as_command().status())
}

fn retry<T, F>(path: &Path, operation: F) -> T
where
    F: FnMut() -> std::io::Result<T>,
{
    match retry_result(path, operation) {
        Ok(value) => value,
        Err(error) => panic!("spawn {path:?}: {error}"),
    }
}

fn retry_result<T, F>(path: &Path, mut operation: F) -> std::io::Result<T>
where
    F: FnMut() -> std::io::Result<T>,
{
    for attempt in 0..50 {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if error.raw_os_error() == Some(26) && attempt < 49 => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}
