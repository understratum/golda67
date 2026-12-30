//! Owner-pending resource budgets for external inputs.
//!
//! The values in this module are the proposed defaults from the coordinator.
//! They are intentionally centralized so the owner can approve or change the
//! complete set without scattering numeric limits through the compiler.

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::diag::Diagnostic;
use crate::span::Span;

pub const MIB: u64 = 1024 * 1024;

// Phase 3: one budget is shared by the complete frontend invocation.  These
// are deliberately kept here (rather than beside individual parser or CTFE
// paths) so nested lexing, macro expansion, type traversal and evaluation
// cannot accidentally create independent unlimited budgets.
pub const INVOCATION_MAX_TOKENS: usize = 8_000_000;
pub const INVOCATION_SOURCE_MAX_BYTES: u64 = 16 * MIB;
pub const INVOCATION_MAX_AST_NODES: usize = 4_000_000;
pub const INVOCATION_MAX_NESTING_DEPTH: usize = 512;
pub const MACRO_EXPANDED_OUTPUT_MAX_BYTES: u64 = 64 * MIB;
pub const MACRO_CAPTURE_MAX_BYTES: u64 = 64 * MIB;
pub const CTFE_MAX_WORK_UNITS: usize = 20_000_000;
// Phase 4a raw module sources use the existing import aggregate ceiling.
// This alias is intentionally not a new numeric allowance: it keeps the raw
// module-input accounting distinct from the single bundled lexer buffer.
pub const INVOCATION_IMPORT_SOURCE_MAX_BYTES: u64 = IMPORT_AGGREGATE_MAX_BYTES;
pub const REPEAT_CLONE_MAX_BYTES: u64 = 64 * MIB;
pub const PERFECT_HASH_MAX_KEYS: usize = 100_000;
pub const PERFECT_HASH_MAX_KEY_BYTES: u64 = 16 * MIB;

/// E0905 is unused by the existing diagnostic numbering (E0904 belongs to the
/// optimizer and E0910 to dependent terms).  Keep all resource exhaustion on
/// one stable code so callers can distinguish it from ordinary syntax/semantic
/// errors, including errors remapped across a macro expansion.
pub const RESOURCE_DIAGNOSTIC_CODE: &str = "E0905";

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

/// Limits for a single compiler invocation.  The structure is public so
/// focused tests can inject tiny limits without allocating adversarial input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvocationBudgetLimits {
    pub source_bytes: u64,
    pub tokens: usize,
    pub ast_nodes: usize,
    pub nesting_depth: usize,
    pub macro_output_bytes: u64,
    pub macro_capture_bytes: u64,
    pub ctfe_work: usize,
    pub allocation_bytes: u64,
    pub perfect_hash_keys: usize,
    pub perfect_hash_key_bytes: u64,
}

impl Default for InvocationBudgetLimits {
    fn default() -> Self {
        Self {
            source_bytes: INVOCATION_SOURCE_MAX_BYTES,
            tokens: INVOCATION_MAX_TOKENS,
            ast_nodes: INVOCATION_MAX_AST_NODES,
            nesting_depth: INVOCATION_MAX_NESTING_DEPTH,
            macro_output_bytes: MACRO_EXPANDED_OUTPUT_MAX_BYTES,
            macro_capture_bytes: MACRO_CAPTURE_MAX_BYTES,
            ctfe_work: CTFE_MAX_WORK_UNITS,
            allocation_bytes: REPEAT_CLONE_MAX_BYTES,
            perfect_hash_keys: PERFECT_HASH_MAX_KEYS,
            perfect_hash_key_bytes: PERFECT_HASH_MAX_KEY_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetErrorKind {
    SourceBytes,
    Tokens,
    AstNodes,
    NestingDepth,
    MacroOutputBytes,
    MacroCaptureBytes,
    CtfeWork,
    AllocationBytes,
    PerfectHashKeys,
    PerfectHashKeyBytes,
    ArithmeticOverflow,
    TypeCycle,
    AllocationFailed,
}

/// A checked accounting failure.  It contains no diagnostic span; the lexer or
/// frontend attaches the current source span when converting it to a
/// `Diagnostic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetError {
    pub kind: BudgetErrorKind,
    pub message: String,
}

impl BudgetError {
    pub fn new(kind: BudgetErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn overflow(message: impl Into<String>) -> Self {
        Self::new(BudgetErrorKind::ArithmeticOverflow, message)
    }

    pub fn type_cycle(name: &str) -> Self {
        Self::new(
            BudgetErrorKind::TypeCycle,
            format!("cyclic type `{name}` has no finite layout"),
        )
    }

    pub fn allocation_failed(message: impl Into<String>) -> Self {
        Self::new(BudgetErrorKind::AllocationFailed, message)
    }
}

/// Convert an accounting failure to the stable resource diagnostic.  Keeping
/// this conversion in the budget module prevents macro/error-remapping code
/// from accidentally assigning a different E-code to exhaustion.
pub fn resource_diagnostic(span: Span, error: &BudgetError) -> Diagnostic {
    Diagnostic::error(
        RESOURCE_DIAGNOSTIC_CODE,
        "compile-time resource budget exceeded",
        span,
        error.message.clone(),
    )
    .with_fix("reduce the input size, nesting depth, expansion, or compile-time work")
}

#[derive(Debug)]
struct BudgetCounters {
    source_bytes: u64,
    expanded_bytes: u64,
    macro_capture_bytes: u64,
    tokens: usize,
    ast_nodes: usize,
    active_nesting: usize,
    ctfe_work: usize,
    allocation_bytes: u64,
    // Once an accounting operation fails, the invocation is poisoned.  This
    // prevents speculative parser scans which return `Option`/`bool` from
    // hiding exhaustion and falling back to an unbounded path.
    failure: Option<BudgetError>,
}

impl Default for BudgetCounters {
    fn default() -> Self {
        Self {
            source_bytes: 0,
            expanded_bytes: 0,
            macro_capture_bytes: 0,
            tokens: 0,
            ast_nodes: 0,
            active_nesting: 0,
            ctfe_work: 0,
            allocation_bytes: 0,
            failure: None,
        }
    }
}

#[derive(Debug)]
struct BudgetState {
    limits: InvocationBudgetLimits,
    counters: Mutex<BudgetCounters>,
}

/// Shareable, invocation-scoped accounting state.  Clones refer to the same
/// counters; in particular, cloning a lexer does not reset a nested expansion
/// or evaluator budget.  A mutex is used instead of thread-local state so two
/// frontend workers cannot accidentally share (or independently reset) a
/// invocation budget.
#[derive(Debug, Clone)]
pub struct InvocationBudget {
    state: Arc<BudgetState>,
}

impl Default for InvocationBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl InvocationBudget {
    pub fn new() -> Self {
        Self::with_limits(InvocationBudgetLimits::default())
    }

    /// Construct the budget for one file/import invocation.
    ///
    /// Local imports are bundled before lexing.  Their source buffers are
    /// charged as they are registered, and the bundled buffer is then lexed
    /// as an already-accounted source.  The existing aggregate import ceiling
    /// is therefore also the ceiling for the raw module-source counter; no
    /// second numeric import limit is introduced.  Per-file, bundled-output,
    /// module-count and depth checks remain in the import bundler.
    pub fn new_for_imports() -> Self {
        let mut limits = InvocationBudgetLimits::default();
        limits.source_bytes = INVOCATION_IMPORT_SOURCE_MAX_BYTES;
        Self::with_limits(limits)
    }

    pub fn with_limits(limits: InvocationBudgetLimits) -> Self {
        Self {
            state: Arc::new(BudgetState {
                limits,
                counters: Mutex::new(BudgetCounters::default()),
            }),
        }
    }

    pub fn limits(&self) -> InvocationBudgetLimits {
        self.state.limits
    }

    /// Whether two handles share the same invocation counters.
    pub(crate) fn same_state(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    fn lock_counters(&self) -> MutexGuard<'_, BudgetCounters> {
        // A panic in unrelated compiler code must not turn a later resource
        // diagnostic into a second panic.  The counters remain usable after
        // poisoning; all updates below are checked.
        self.state.counters.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn charge_usize(
        &self,
        kind: BudgetErrorKind,
        current: &mut usize,
        amount: usize,
        limit: usize,
        what: &str,
    ) -> Result<(), BudgetError> {
        let next = current.checked_add(amount).ok_or_else(|| {
            BudgetError::overflow(format!("{what} counter overflow"))
        })?;
        if next > limit {
            return Err(BudgetError::new(
                kind,
                format!("{what} exceeds the {limit} limit"),
            ));
        }
        *current = next;
        Ok(())
    }

    fn charge_u64(
        &self,
        kind: BudgetErrorKind,
        current: &mut u64,
        amount: u64,
        limit: u64,
        what: &str,
    ) -> Result<(), BudgetError> {
        let next = current.checked_add(amount).ok_or_else(|| {
            BudgetError::overflow(format!("{what} counter overflow"))
        })?;
        if next > limit {
            return Err(BudgetError::new(
                kind,
                format!("{what} exceeds the {limit} byte limit"),
            ));
        }
        *current = next;
        Ok(())
    }

    /// Poison the invocation with the first resource failure.  Diagnostics
    /// created directly by a parser check (rather than by a charging helper)
    /// use this path as well, so speculative `Option`/`bool` scans cannot hide
    /// exhaustion by discarding the returned diagnostic.
    pub fn record_failure(&self, error: BudgetError) {
        let mut counters = self.lock_counters();
        if counters.failure.is_none() {
            counters.failure = Some(error);
        }
    }

    /// Convert and record a resource failure at the point where the current
    /// source span is known.  Charging helpers already record their own error;
    /// recording an identical first failure again is intentionally idempotent.
    pub fn resource_diagnostic(&self, span: Span, error: &BudgetError) -> Diagnostic {
        // The first resource failure is the invocation's authoritative error.
        // A speculative fallback may observe a later failure while unwinding,
        // but must not replace the original diagnostic or succeed afterward.
        let error = self.failure().unwrap_or_else(|| error.clone());
        self.record_failure(error.clone());
        resource_diagnostic(span, &error)
    }

    fn record_result<T>(&self, result: &Result<T, BudgetError>) {
        if let Err(error) = result {
            self.record_failure(error.clone());
        }
    }

    /// Return the first resource-accounting failure, if any.  Clones of an
    /// invocation budget observe the same failure.
    pub fn failure(&self) -> Option<BudgetError> {
        self.lock_counters().failure.clone()
    }

    /// Fail closed at invocation boundaries, including paths which use
    /// speculative `Option`/`bool` scanners internally.
    pub fn ensure_ok(&self) -> Result<(), BudgetError> {
        match self.failure() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Check that a source buffer fits without charging it.  Diagnostic
    /// wrappers use this before cloning a source into `SourceFile`; the lexer
    /// remains responsible for the one actual source-byte charge.
    pub fn ensure_source_capacity(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let amount = u64::try_from(amount)
                .map_err(|_| BudgetError::overflow("source byte count does not fit u64"))?;
            let counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            let next = counters.source_bytes.checked_add(amount).ok_or_else(|| {
                BudgetError::overflow("source input byte counter overflow")
            })?;
            if next > self.state.limits.source_bytes {
                return Err(BudgetError::new(
                    BudgetErrorKind::SourceBytes,
                    format!("source input exceeds the {} byte limit", self.state.limits.source_bytes),
                ));
            }
            Ok(())
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_source_bytes(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let amount = u64::try_from(amount)
                .map_err(|_| BudgetError::overflow("source byte count does not fit u64"))?;
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_u64(
                BudgetErrorKind::SourceBytes,
                &mut counters.source_bytes,
                amount,
                self.state.limits.source_bytes,
                "source input",
            )
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_expanded_bytes(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let amount = u64::try_from(amount)
                .map_err(|_| BudgetError::overflow("expanded byte count does not fit u64"))?;
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_u64(
                BudgetErrorKind::MacroOutputBytes,
                &mut counters.expanded_bytes,
                amount,
                self.state.limits.macro_output_bytes,
                "macro expanded output",
            )
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_macro_capture_bytes(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let amount = u64::try_from(amount)
                .map_err(|_| BudgetError::overflow("macro capture byte count does not fit u64"))?;
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_u64(
                BudgetErrorKind::MacroCaptureBytes,
                &mut counters.macro_capture_bytes,
                amount,
                self.state.limits.macro_capture_bytes,
                "captured macro source",
            )
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_tokens(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_usize(
                BudgetErrorKind::Tokens,
                &mut counters.tokens,
                amount,
                self.state.limits.tokens,
                "token count",
            )
        })();
        self.record_result(&result);
        result
    }

    /// AST nodes and type traversals deliberately share one counter.
    pub fn charge_ast_node(&self) -> Result<(), BudgetError> {
        self.charge_ast_nodes(1)
    }

    pub fn charge_ast_nodes(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_usize(
                BudgetErrorKind::AstNodes,
                &mut counters.ast_nodes,
                amount,
                self.state.limits.ast_nodes,
                "AST node/type traversal count",
            )
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_ctfe_work(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_usize(
                BudgetErrorKind::CtfeWork,
                &mut counters.ctfe_work,
                amount,
                self.state.limits.ctfe_work,
                "CTFE work",
            )
        })();
        self.record_result(&result);
        result
    }

    /// Charge a repeat/clone before its vector or cloned payload is allocated.
    pub fn charge_allocation(&self, elements: usize, element_bytes: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            // Even a zero-sized element has a vector slot and clone/drop
            // work.  Account for at least one byte per element so a huge
            // zero-sized repeat cannot turn a zero byte product into an
            // unbounded allocation.
            let bytes = elements.checked_mul(element_bytes.max(1)).ok_or_else(|| {
                BudgetError::overflow("repeat/clone byte count overflow")
            })?;
            self.charge_allocation_bytes(bytes)
        })();
        self.record_result(&result);
        result
    }

    pub fn charge_allocation_bytes(&self, amount: usize) -> Result<(), BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let amount = u64::try_from(amount)
                .map_err(|_| BudgetError::overflow("allocation byte count does not fit u64"))?;
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            self.charge_u64(
                BudgetErrorKind::AllocationBytes,
                &mut counters.allocation_bytes,
                amount,
                self.state.limits.allocation_bytes,
                "repeat/clone allocation",
            )
        })();
        self.record_result(&result);
        result
    }

    pub fn enter_nesting(&self) -> Result<NestingGuard, BudgetError> {
        self.ensure_ok()?;
        let result = (|| {
            let mut counters = self.lock_counters();
            if let Some(error) = &counters.failure {
                return Err(error.clone());
            }
            let next = counters.active_nesting.checked_add(1).ok_or_else(|| {
                BudgetError::overflow("nesting depth counter overflow")
            })?;
            if next > self.state.limits.nesting_depth {
                return Err(BudgetError::new(
                    BudgetErrorKind::NestingDepth,
                    format!("nesting depth exceeds the {} limit", self.state.limits.nesting_depth),
                ));
            }
            counters.active_nesting = next;
            Ok(NestingGuard { budget: self.clone() })
        })();
        self.record_result(&result);
        result
    }

    fn leave_nesting(&self) {
        let mut counters = self.lock_counters();
        counters.active_nesting = counters.active_nesting.saturating_sub(1);
    }

    pub fn snapshot(&self) -> (u64, u64, u64, usize, usize, usize, usize, u64) {
        let c = self.lock_counters();
        (
            c.source_bytes,
            c.expanded_bytes,
            c.macro_capture_bytes,
            c.tokens,
            c.ast_nodes,
            c.active_nesting,
            c.ctfe_work,
            c.allocation_bytes,
        )
    }
}

/// RAII guard for recursive parser/type traversal.  Dropping it on every error
/// path prevents a rejected invocation from leaving a stale active depth.
#[derive(Debug)]
pub struct NestingGuard {
    budget: InvocationBudget,
}

impl Drop for NestingGuard {
    fn drop(&mut self) {
        self.budget.leave_nesting();
    }
}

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
