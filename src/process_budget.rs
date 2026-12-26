//! Bounded execution of compiled Golda programs.
//!
//! The production wrapper uses the owner-pending constants from
//! `input_budgets`; the internal parameterized runner keeps tests fast while
//! exercising the same timeout and output-accounting logic.

use crate::input_budgets::{
    COMPILED_PROGRAM_OUTPUT_MAX_BYTES, COMPILED_PROGRAM_TIMEOUT_SECS,
};
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(10);
const READ_BUFFER_SIZE: usize = 8192;

#[derive(Debug)]
pub enum ProcessError {
    Io(io::Error),
    Timeout,
    OutputTooLarge,
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Timeout => write!(
                formatter,
                "execution exceeded the {COMPILED_PROGRAM_TIMEOUT_SECS} second limit"
            ),
            Self::OutputTooLarge => write!(
                formatter,
                "output exceeds the {COMPILED_PROGRAM_OUTPUT_MAX_BYTES} byte limit"
            ),
        }
    }
}

impl std::error::Error for ProcessError {}

pub struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
struct OutputState {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    total_bytes: u64,
}

struct OutputBudget {
    max_bytes: u64,
    state: Mutex<OutputState>,
    overflow: AtomicBool,
}

impl OutputBudget {
    fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            state: Mutex::new(OutputState::default()),
            overflow: AtomicBool::new(false),
        }
    }

    fn is_overflow(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy)]
enum StreamKind {
    Stdout,
    Stderr,
}

type ReaderMessage = (StreamKind, io::Result<()>);

fn read_bounded_stream<R: Read>(
    mut reader: R,
    kind: StreamKind,
    budget: Arc<OutputBudget>,
) -> io::Result<()> {
    let mut buffer = [0u8; READ_BUFFER_SIZE];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }

        let mut state = budget.state.lock().map_err(|_| {
            io::Error::new(io::ErrorKind::Other, "compiled program output lock is poisoned")
        })?;
        let amount = read as u64;
        if amount > budget.max_bytes.saturating_sub(state.total_bytes) {
            budget.overflow.store(true, Ordering::Release);
            return Ok(());
        }
        match kind {
            StreamKind::Stdout => state.stdout.extend_from_slice(&buffer[..read]),
            StreamKind::Stderr => state.stderr.extend_from_slice(&buffer[..read]),
        }
        state.total_bytes += amount;
    }
}

fn spawn_reader<R>(
    reader: R,
    kind: StreamKind,
    budget: Arc<OutputBudget>,
    sender: mpsc::Sender<ReaderMessage>,
) -> thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let result = read_bounded_stream(reader, kind, budget);
        let _ = sender.send((kind, result));
    })
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn run_with_budget(
    command: &mut Command,
    timeout: Duration,
    max_output_bytes: u64,
) -> Result<ProcessOutput, ProcessError> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(ProcessError::Io)?;

    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            stop_child(&mut child);
            return Err(ProcessError::Io(io::Error::new(
                io::ErrorKind::Other,
                "compiled program stdout was not piped",
            )));
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            stop_child(&mut child);
            return Err(ProcessError::Io(io::Error::new(
                io::ErrorKind::Other,
                "compiled program stderr was not piped",
            )));
        }
    };

    let budget = Arc::new(OutputBudget::new(max_output_bytes));
    let (sender, receiver) = mpsc::channel();
    let stdout_reader = spawn_reader(
        stdout,
        StreamKind::Stdout,
        budget.clone(),
        sender.clone(),
    );
    let stderr_reader = spawn_reader(stderr, StreamKind::Stderr, budget.clone(), sender);

    let started = Instant::now();
    let mut status = None;
    let mut stdout_done = false;
    let mut stderr_done = false;

    loop {
        if budget.is_overflow() {
            stop_child(&mut child);
            return Err(ProcessError::OutputTooLarge);
        }

        loop {
            match receiver.try_recv() {
                Ok((kind, result)) => {
                    if let Err(error) = result {
                        stop_child(&mut child);
                        return Err(ProcessError::Io(error));
                    }
                    match kind {
                        StreamKind::Stdout => stdout_done = true,
                        StreamKind::Stderr => stderr_done = true,
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if !stdout_done || !stderr_done {
                        stop_child(&mut child);
                        return Err(ProcessError::Io(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "compiled program output reader stopped unexpectedly",
                        )));
                    }
                    break;
                }
            }
        }

        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit_status)) => status = Some(exit_status),
                Ok(None) => {}
                Err(error) => {
                    stop_child(&mut child);
                    return Err(ProcessError::Io(error));
                }
            }
        }

        if status.is_some() && stdout_done && stderr_done {
            break;
        }
        if budget.is_overflow() {
            stop_child(&mut child);
            return Err(ProcessError::OutputTooLarge);
        }

        let elapsed = started.elapsed();
        if elapsed >= timeout {
            stop_child(&mut child);
            return Err(ProcessError::Timeout);
        }
        thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(elapsed)));
    }

    // Both completion messages were received, so these joins cannot wait for
    // more pipe input. They also ensure no reader outlives a successful run.
    if stdout_reader.join().is_err() || stderr_reader.join().is_err() {
        return Err(ProcessError::Io(io::Error::new(
            io::ErrorKind::Other,
            "compiled program output reader panicked",
        )));
    }
    if budget.is_overflow() {
        return Err(ProcessError::OutputTooLarge);
    }

    let mut state = budget.state.lock().map_err(|_| {
        ProcessError::Io(io::Error::new(
            io::ErrorKind::Other,
            "compiled program output lock is poisoned",
        ))
    })?;
    Ok(ProcessOutput {
        status: status.expect("process status is set when readers finish"),
        stdout: std::mem::take(&mut state.stdout),
        stderr: std::mem::take(&mut state.stderr),
    })
}

pub fn run_compiled_program(command: &mut Command) -> Result<ProcessOutput, ProcessError> {
    run_with_budget(
        command,
        Duration::from_secs(COMPILED_PROGRAM_TIMEOUT_SECS),
        COMPILED_PROGRAM_OUTPUT_MAX_BYTES,
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        command
    }

    #[test]
    fn output_limit_accepts_exact_and_rejects_over() {
        let mut exact = shell("printf 1234");
        let output = run_with_budget(&mut exact, Duration::from_secs(2), 4).unwrap();
        assert_eq!(output.stdout, b"1234");

        let mut over = shell("printf 12345");
        assert!(matches!(
            run_with_budget(&mut over, Duration::from_secs(2), 4),
            Err(ProcessError::OutputTooLarge)
        ));
    }

    #[test]
    fn nonzero_status_and_both_streams_are_preserved() {
        let mut command = shell("printf out; printf err >&2; exit 7");
        let output = run_with_budget(&mut command, Duration::from_secs(2), 1024).unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
    }

    #[test]
    fn output_limit_is_shared_by_stdout_and_stderr() {
        let mut exact = shell("printf 12; printf 34 >&2");
        let output = run_with_budget(&mut exact, Duration::from_secs(2), 4).unwrap();
        assert_eq!(output.stdout, b"12");
        assert_eq!(output.stderr, b"34");

        let mut over = shell("printf 123 >&2; printf 12");
        assert!(matches!(
            run_with_budget(&mut over, Duration::from_secs(2), 4),
            Err(ProcessError::OutputTooLarge)
        ));
    }

    #[test]
    fn timeout_kills_the_compiled_program() {
        let mut command = shell("exec sleep 2");
        let started = Instant::now();
        assert!(matches!(
            run_with_budget(&mut command, Duration::from_millis(20), 1024),
            Err(ProcessError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_output_limit_boundaries_are_enforced() {
        let max = COMPILED_PROGRAM_OUTPUT_MAX_BYTES;
        let mut exact = shell(&format!("head -c {max} /dev/zero"));
        let output = run_with_budget(&mut exact, Duration::from_secs(10), max).unwrap();
        assert_eq!(output.stdout.len() as u64, max);

        let mut over = shell(&format!("head -c {} /dev/zero", max + 1));
        assert!(matches!(
            run_with_budget(&mut over, Duration::from_secs(10), max),
            Err(ProcessError::OutputTooLarge)
        ));
    }
}
