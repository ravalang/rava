//! Preparation tools share the worker supervisor's owned process-group boundary.
//! The only timer here bounds settlement after cancellation or terminal exit.
use super::*;

const DRAIN_BYTES: usize = 8192;

#[derive(Clone, Copy)]
enum OutputPolicy {
    Legacy { stderr: usize },
    Probe { stdout: usize, stderr: usize },
}
impl OutputPolicy {
    fn strict(self) -> bool {
        matches!(self, Self::Probe { .. })
    }
    fn stderr(self) -> usize {
        match self {
            Self::Legacy { stderr } | Self::Probe { stderr, .. } => stderr,
        }
    }
    fn stdout(self) -> usize {
        match self {
            Self::Legacy { .. } => 0,
            Self::Probe { stdout, .. } => stdout,
        }
    }
}

fn drain(
    reader: &mut impl Read,
    capture: &mut Capture,
    limit: usize,
    strict: bool,
) -> io::Result<bool> {
    let mut bytes = [0u8; DRAIN_BYTES];
    for _ in 0..4 {
        match reader.read(&mut bytes) {
            Ok(0) => return Ok(true),
            Ok(length) => {
                capture.observed_bytes = capture
                    .observed_bytes
                    .checked_add(length as u64)
                    .ok_or_else(|| invalid("tool output byte count overflow"))?;
                let keep = length.min(limit.saturating_sub(capture.prefix.len()));
                if !strict {
                    capture
                        .prefix
                        .try_reserve(keep)
                        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
                }
                capture.prefix.extend_from_slice(&bytes[..keep]);
                capture.exceeded |= keep < length;
                if strict && capture.exceeded {
                    return Ok(false);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn admitted(resource: &'static str, maximum: usize, observed: usize) -> Result<(), ProbeError> {
    if observed > maximum {
        return Err(ProbeError::Limit(
            rava_source::configuration::ConfigurationLimit {
                resource,
                maximum,
                observed,
            },
        ));
    }
    Ok(())
}

pub(in crate::test_process) fn probe(
    command: Command,
    cancellation: &AtomicBool,
    stdout_limit: usize,
    stderr_limit: usize,
    remaining_metadata: usize,
) -> Result<ProbeReport, ProbeError> {
    let maximum = remaining_metadata.min(rava_source::configuration::MAX_CONFIGURATION_BYTES);
    let header = std::mem::size_of::<ProbeReport>();
    admitted("native probe metadata bytes", maximum, header)?;
    let mut report = ProbeReport {
        metadata_bytes: header,
        ..ProbeReport::default()
    };
    if cancellation.load(Ordering::Acquire) {
        report.process.cancelled = true;
        report.process.settlement.group_absent = true;
        return Ok(report);
    }
    admitted(
        "native probe stdout bytes",
        MAX_PROBE_STREAM_BYTES,
        stdout_limit,
    )?;
    admitted(
        "native probe stderr bytes",
        MAX_PROBE_STREAM_BYTES,
        stderr_limit,
    )?;
    admitted(
        "native probe metadata bytes",
        maximum,
        header + stdout_limit + stderr_limit + DRAIN_BYTES,
    )?;
    report
        .stdout
        .prefix
        .try_reserve_exact(stdout_limit)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    let stdout_capacity = report.stdout.prefix.capacity();
    admitted(
        "native probe metadata bytes",
        maximum,
        header + stdout_capacity + stderr_limit + DRAIN_BYTES,
    )?;
    report
        .process
        .stderr
        .prefix
        .try_reserve_exact(stderr_limit)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    report.metadata_bytes = header + stdout_capacity + report.process.stderr.prefix.capacity();
    admitted(
        "native probe metadata bytes",
        maximum,
        report.metadata_bytes + DRAIN_BYTES,
    )?;
    supervise(
        command,
        cancellation,
        OutputPolicy::Probe {
            stdout: stdout_limit,
            stderr: stderr_limit,
        },
        report,
    )
    .map_err(ProbeError::Io)
}

pub(in crate::test_process) fn run(
    command: Command,
    cancellation: &AtomicBool,
    stderr_limit: usize,
) -> io::Result<ToolReport> {
    Ok(supervise(
        command,
        cancellation,
        OutputPolicy::Legacy {
            stderr: stderr_limit,
        },
        ProbeReport::default(),
    )?
    .process)
}

fn supervise(
    mut command: Command,
    cancellation: &AtomicBool,
    policy: OutputPolicy,
    mut outcome: ProbeReport,
) -> io::Result<ProbeReport> {
    let report = &mut outcome.process;
    if cancellation.load(Ordering::Acquire) {
        report.cancelled = true;
        report.settlement.group_absent = true;
        return Ok(outcome);
    }
    command
        .stdin(Stdio::null())
        .stdout(if policy.strict() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped())
        .process_group(0);
    let mut owned = OwnedChild {
        child: command.spawn()?,
        settled: false,
    };
    report.spawned = true;
    let mut stderr = owned
        .child
        .stderr
        .take()
        .ok_or_else(|| invalid("missing tool stderr pipe"))?;
    // A setup error still drops the live OwnedChild, which kills and reaps it.
    nonblocking(stderr.as_raw_fd())?;
    let mut stdout = if policy.strict() {
        let pipe = owned
            .child
            .stdout
            .take()
            .ok_or_else(|| invalid("missing tool stdout pipe"))?;
        nonblocking(pipe.as_raw_fd())?;
        Some(pipe)
    } else {
        None
    };
    let mut stdout_eof = stdout.is_none();
    let mut eof = false;
    let mut status: Option<ExitStatus> = None;
    let mut abort_at: Option<Instant> = None;
    let mut exited_at: Option<Instant> = None;
    loop {
        if cancellation.load(Ordering::Acquire) {
            report.cancelled = true;
        }
        if !stdout_eof {
            match drain(
                stdout.as_mut().expect("owned stdout pipe"),
                &mut outcome.stdout,
                policy.stdout(),
                true,
            ) {
                Ok(done) => stdout_eof = done,
                Err(error) => {
                    report.fault.get_or_insert(Fault::Io(error.kind()));
                    stdout_eof = true;
                }
            }
            if outcome.stdout.exceeded {
                report
                    .fault
                    .get_or_insert(Fault::OutputLimit(Stream::Stdout));
            }
        }
        if !eof {
            match drain(
                &mut stderr,
                &mut report.stderr,
                policy.stderr(),
                policy.strict(),
            ) {
                Ok(done) => eof = done,
                Err(error) => {
                    report.fault.get_or_insert(Fault::Io(error.kind()));
                    // Stop trusting the stream after an I/O error. The process
                    // is settled below; no unbounded retry can delay cancellation.
                    eof = true;
                }
            }
        }
        if policy.strict() && report.stderr.exceeded {
            report
                .fault
                .get_or_insert(Fault::OutputLimit(Stream::Stderr));
        }
        if status.is_none() {
            match owned.child.try_wait() {
                Ok(value) => status = value,
                Err(error) => {
                    report.fault.get_or_insert(Fault::Io(error.kind()));
                }
            }
        }
        if let Some(status) = status {
            let exited = exited_at.get_or_insert_with(Instant::now);
            report.exit_code = status.code();
            report.signal = status.signal();
            report.settlement.leader_reaped = true;
            match group(owned.child.id(), 0) {
                Ok(false) => report.settlement.group_absent = true,
                Ok(true) => {
                    // An ordinary tool exit cannot transfer ownership of its
                    // descendants. During cancellation, the leader may be
                    // reaped before the rest of the group has settled; the
                    // bounded TERM/KILL path below still owns that group.
                    if !report.cancelled {
                        report.fault.get_or_insert(Fault::Settlement);
                    }
                }
                Err(error) => {
                    report.fault.get_or_insert(Fault::Io(error.kind()));
                }
            }
            if eof && stdout_eof && report.settlement.group_absent {
                break;
            }
            // Even a descriptor retained outside the original process group
            // cannot hold up the preparation owner after its leader has exited.
            if exited.elapsed() >= REAP_LIMIT {
                report.fault.get_or_insert(Fault::Settlement);
                break;
            }
        }
        if (report.cancelled || report.fault.is_some()) && abort_at.is_none() {
            report.settlement.term_requested = true;
            if let Err(error) = group(owned.child.id(), libc::SIGTERM) {
                report.fault.get_or_insert(Fault::Io(error.kind()));
            }
            abort_at = Some(Instant::now());
        }
        if let Some(abort) = abort_at {
            if abort.elapsed() >= TERM_GRACE && !report.settlement.kill_requested {
                report.settlement.kill_requested = true;
                let _ = group(owned.child.id(), libc::SIGKILL);
                if status.is_none() {
                    let _ = owned.child.kill();
                }
            }
            if abort.elapsed() >= TERM_GRACE + REAP_LIMIT {
                report.fault.get_or_insert(Fault::Settlement);
                break;
            }
        }
        let mut poll = [
            libc::pollfd {
                fd: if stdout_eof {
                    -1
                } else {
                    stdout.as_ref().expect("owned stdout pipe").as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if eof { -1 } else { stderr.as_raw_fd() },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // This poll only controls cancellation responsiveness and pipe draining.
        // The tool's preparation duration has no execution deadline.
        if unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as libc::nfds_t, 5) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                report.fault.get_or_insert(Fault::Io(error.kind()));
            }
        }
    }
    owned.settled = report.settlement.leader_reaped && report.settlement.group_absent;
    if !owned.settled {
        report.fault.get_or_insert(Fault::Settlement);
    }
    Ok(outcome)
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "probe_tests.rs"]
mod probe_tests;
