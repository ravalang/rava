//! Owned Unix worker channels and lifetime for the private test protocol.
//! Capsule interpretation and sanitized diagnostic/test identity validation are
//! supplied by the checked runner. This boundary owns framing, phases and reaping.
use std::{fs::File, process::Command, sync::atomic::AtomicBool, time::Duration};

pub const CONTROL_LIMIT: usize = 4_096;
pub const STATE_LIMIT: usize = 65_536;
pub const OUTPUT_LIMIT: usize = 65_536;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(30_000);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlIdentity {
    pub prepared_digest: String,
    pub export_digest: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    PreparationFailure,
    Result,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    Protocol(&'static str),
    OutputLimit(Stream),
    Timeout,
    Cancelled,
    Io(std::io::ErrorKind),
    Exit(Option<i32>),
    Signal(i32),
    Settlement,
}
#[derive(Debug, Default)]
pub struct Capture {
    pub prefix: Vec<u8>,
    pub observed_bytes: u64,
    pub exceeded: bool,
}
#[derive(Debug, Default)]
pub struct Settlement {
    pub term_requested: bool,
    pub kill_requested: bool,
    pub leader_reaped: bool,
    pub group_absent: bool,
}
#[derive(Debug)]
pub struct ProcessReport {
    pub preparation_failure: Option<Vec<u8>>,
    pub result: Option<Vec<u8>>,
    pub stdout: Capture,
    pub stderr: Capture,
    /// Absent if START was never sent. Includes settlement after START.
    pub duration: Option<Duration>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub fault: Option<Fault>,
    pub settlement: Settlement,
}

#[derive(Debug)]
pub enum WorkerValidationError {
    Invalid(&'static str),
    Limit(rava_source::configuration::ConfigurationLimit),
}
#[derive(Debug)]
pub enum WorkerError {
    Io(std::io::Error),
    Limit(rava_source::configuration::ConfigurationLimit),
}
/// One settled worker and its retained capture storage.
#[derive(Debug)]
pub struct WorkerReport {
    process: ProcessReport,
    spawned: bool,
    metadata_limit: Option<rava_source::configuration::ConfigurationLimit>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl WorkerReport {
    pub fn process(&self) -> &ProcessReport {
        &self.process
    }
    pub fn spawned(&self) -> bool {
        self.spawned
    }
    pub fn metadata_limit(&self) -> Option<&rava_source::configuration::ConfigurationLimit> {
        self.metadata_limit.as_ref()
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

/// Run with a shared metadata allowance. The caller counts Command/spawn
/// scratch, the capsule, identity and callback owners before this allowance.
/// The callback receives the remainder beside all live supervisor allocations.
pub fn run_admitted(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    remaining_metadata: usize,
    validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> Result<WorkerReport, WorkerError> {
    #[cfg(unix)]
    {
        unix::run_admitted(
            command,
            capsule,
            identity,
            timeout,
            cancellation,
            remaining_metadata,
            validate,
        )
    }
    #[cfg(not(unix))]
    {
        let _ = (
            command,
            capsule,
            identity,
            timeout,
            cancellation,
            remaining_metadata,
            validate,
        );
        Err(WorkerError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "owned worker supervision requires Unix",
        )))
    }
}

/// Preparation tool outcome. An already requested cancellation returns with
/// `spawned == false`. Nonzero exits and signals retain their actual status;
/// I/O and process-settlement faults are reported separately.
#[derive(Debug, Default)]
pub struct ToolReport {
    pub spawned: bool,
    pub cancelled: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stderr: Capture,
    pub fault: Option<Fault>,
    pub settlement: Settlement,
}

pub const MAX_PROBE_STREAM_BYTES: usize = 1024 * 1024;

/// Complete bounded preparation output and its owned storage receipt.
#[derive(Debug, Default)]
pub struct ProbeReport {
    pub process: ToolReport,
    pub stdout: Capture,
    metadata_bytes: usize,
}
impl ProbeReport {
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}

#[derive(Debug)]
pub enum ProbeError {
    Io(std::io::Error),
    Limit(rava_source::configuration::ConfigurationLimit),
}
impl std::fmt::Display for ProbeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::Limit(limit) => write!(
                formatter,
                "{} exceeds its allowance: {} > {}",
                limit.resource, limit.observed, limit.maximum
            ),
        }
    }
}
impl std::error::Error for ProbeError {}
impl From<std::io::Error> for ProbeError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Observe both preparation streams within admitted storage. Excess output
/// triggers owned TERM/KILL/reap settlement. The caller supplies the complete
/// command, environment and working directory.
pub fn run_probe(
    command: Command,
    cancellation: &AtomicBool,
    stdout_limit: usize,
    stderr_limit: usize,
    remaining_metadata: usize,
) -> Result<ProbeReport, ProbeError> {
    #[cfg(unix)]
    {
        unix::tool::probe(
            command,
            cancellation,
            stdout_limit,
            stderr_limit,
            remaining_metadata,
        )
    }
    #[cfg(not(unix))]
    {
        let _ = (
            command,
            cancellation,
            stdout_limit,
            stderr_limit,
            remaining_metadata,
        );
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "owned preparation probe requires Unix",
        )
        .into())
    }
}

/// Run one owned preparation tool without an execution deadline. Standard input
/// and output are null; stderr retains `stderr_limit` bytes and drains the rest.
/// Cancellation settles the owned process group before returning its outcome.
pub fn run_tool(
    command: Command,
    cancellation: &AtomicBool,
    stderr_limit: usize,
) -> std::io::Result<ToolReport> {
    #[cfg(unix)]
    {
        unix::tool::run(command, cancellation, stderr_limit)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, cancellation, stderr_limit);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "owned preparation tool requires Unix",
        ))
    }
}

/// Spawn one worker with an already opened read-only capsule. `validate` must
/// strictly validate nested diagnostic/test fields and bind them to the parent's
/// retained source/test map. Preparation has no execution deadline. The command
/// is consumed because its private inheritance setup applies to this spawn only.
/// Open the retained capsule afresh for each run: the inherited descriptor shares
/// the open-file read offset with this handle.
pub fn run(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    validate: impl FnMut(FrameKind, &[u8]) -> Result<(), &'static str>,
) -> std::io::Result<ProcessReport> {
    #[cfg(unix)]
    {
        unix::run(command, capsule, identity, timeout, cancellation, validate)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, capsule, identity, timeout, cancellation, validate);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "test worker process boundary requires Unix",
        ))
    }
}

#[cfg(unix)]
pub use unix::{SignalCancellation, WorkerChannels, native_status};

#[cfg(not(unix))]
pub fn native_status(command: &mut Command) -> std::io::Result<std::process::ExitStatus> {
    command.status()
}
#[cfg(unix)]
#[path = "test_process/unix.rs"]
mod unix;
/// Owned descriptor helpers that `rava launch` shares with the test process boundary.
pub(crate) use unix::{duplicate, pipe};

#[cfg(unix)]
#[allow(unsafe_code)]
pub mod launch;
