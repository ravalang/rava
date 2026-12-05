//! One step's process group under `native-host-v1` limits (Design 65 section 5;
//! Design 110 decision 6).
//!
//! The step runs in its own process group with a clean environment and with
//! `RLIMIT_CPU` and `RLIMIT_FSIZE` set before exec. Every 100 ms the supervisor
//! samples the group's members, their CPU time and resident memory, and the
//! wall clock, staging and log sizes. A breach or cancellation sends TERM to
//! the group, waits a grace period, sends KILL and reaps. A member left in the
//! group after the step's process exits is an escaped process: the group is
//! killed and the build fails. macOS does not enforce address-space limits, so
//! memory is observed rather than enforced.
//!
//! OS boundary: `setrlimit` runs between fork and exec (async-signal-safe);
//! `proc_listpids`, `proc_pidinfo`, `killpg`, `getrusage` and
//! `mach_timebase_info` receive owned, initialized buffers sized for them. On
//! Linux the members, CPU times and resident memory come from `/proc`.
#![allow(unsafe_code)]
use super::staging::tree_size;
use rava_source::native::{NativeError, NativeReason};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::File,
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const SAMPLE: Duration = Duration::from_millis(100);
const TERM_GRACE: Duration = Duration::from_secs(2);
const SETTLE_LIMIT: Duration = Duration::from_secs(5);

pub struct StepCommand {
    pub key: String,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub cwd: PathBuf,
    pub environment: Vec<(OsString, OsString)>,
    pub stdout: PathBuf,
    pub stderr: PathBuf,
}

/// What remains of the build's limits; each step draws from it.
#[derive(Debug)]
pub struct Remaining {
    pub processes: u64,
    pub concurrent: u64,
    pub cpu_seconds: f64,
    pub deadline: Instant,
    pub memory_bytes: u64,
    pub staging_bytes: u64,
    pub log_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepReport {
    pub key: String,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub cpu_seconds: f64,
    pub peak_memory_bytes: u64,
    pub processes: u64,
    pub peak_concurrent: u64,
    pub elapsed_seconds: f64,
}
impl StepReport {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }
}

fn limit(
    name: &str,
    observed: impl std::fmt::Display,
    allowed: impl std::fmt::Display,
) -> NativeError {
    NativeError::new(
        NativeReason::BuildLimit,
        format!("the build exceeded {name}: observed {observed}, allowed {allowed}"),
    )
}
fn host(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::BuildFailed, detail)
}

use platform::{members, task, timebase};

/// macOS: `proc_listpids`, `proc_pidinfo` and `mach_timebase_info`.
#[cfg(target_os = "macos")]
mod platform {
    const PROC_PGRP_ONLY: u32 = 2;
    const MAX_MEMBERS: usize = 4096;

    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
    }

    /// Nanoseconds per Mach absolute-time unit, for task CPU times.
    pub(super) fn timebase() -> f64 {
        let mut info = Timebase { numer: 0, denom: 0 };
        // The struct is owned and initialized; the call only writes it.
        let status = unsafe { mach_timebase_info(&mut info) };
        if status != 0 || info.denom == 0 {
            1.0
        } else {
            info.numer as f64 / info.denom as f64
        }
    }

    /// The live members of a process group.
    pub(super) fn members(group: i32) -> Vec<i32> {
        let mut pids = vec![0i32; MAX_MEMBERS];
        let bytes = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
        // proc_listpids writes at most `bytes` into the owned buffer.
        let written = unsafe {
            libc::proc_listpids(
                PROC_PGRP_ONLY,
                group as u32,
                pids.as_mut_ptr().cast(),
                bytes,
            )
        };
        if written <= 0 {
            return vec![];
        }
        pids.truncate(written as usize / std::mem::size_of::<i32>());
        pids.retain(|pid| *pid > 0);
        pids
    }

    /// Resident bytes and CPU seconds of one process, if it still exists.
    pub(super) fn task(pid: i32, nanoseconds_per_unit: f64) -> Option<(u64, f64)> {
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        // The owned, zeroed struct is exactly the size passed.
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKINFO,
                0,
                (&mut info as *mut libc::proc_taskinfo).cast(),
                size,
            )
        };
        (written == size).then(|| {
            let units = info.pti_total_user.saturating_add(info.pti_total_system);
            (
                info.pti_resident_size,
                units as f64 * nanoseconds_per_unit / 1e9,
            )
        })
    }
}

/// Linux: the same facts from `/proc/<pid>/stat`, whose CPU times are in clock ticks.
#[cfg(target_os = "linux")]
mod platform {
    /// The fields of `/proc/<pid>/stat` after the command name, which may itself hold spaces
    /// and parentheses, so the line is split after its last `)`.
    fn stat(pid: i32) -> Option<Vec<String>> {
        let line = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &line[line.rfind(')')? + 1..];
        Some(rest.split_whitespace().map(str::to_owned).collect())
    }

    /// Nanoseconds per clock tick, for task CPU times.
    pub(super) fn timebase() -> f64 {
        // sysconf only reads a configuration value.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if ticks <= 0 { 1e7 } else { 1e9 / ticks as f64 }
    }

    /// The live members of a process group: every process whose group is `group`, leaving out
    /// zombies, which have exited and only wait to be reaped.
    pub(super) fn members(group: i32) -> Vec<i32> {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return vec![];
        };
        entries
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter(|pid| {
                // After the name: state, parent, process group.
                stat(*pid).is_some_and(|fields| {
                    fields.first().map(String::as_str) != Some("Z")
                        && fields.get(2).and_then(|g| g.parse::<i32>().ok()) == Some(group)
                })
            })
            .collect()
    }

    /// Resident bytes and CPU seconds of one process, if it still exists and has not exited.
    pub(super) fn task(pid: i32, nanoseconds_per_unit: f64) -> Option<(u64, f64)> {
        let fields = stat(pid)?;
        if fields.first().map(String::as_str) == Some("Z") {
            return None;
        }
        // After the name, user and system time are fields 12 and 13, resident pages field 22.
        let user: u64 = fields.get(11)?.parse().ok()?;
        let system: u64 = fields.get(12)?.parse().ok()?;
        let pages: u64 = fields.get(21)?.parse().ok()?;
        // sysconf only reads a configuration value.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        Some((
            pages.saturating_mul(page),
            user.saturating_add(system) as f64 * nanoseconds_per_unit / 1e9,
        ))
    }
}

/// Reap `pid` if it has exited, returning its wait status and the CPU seconds
/// of it and every descendant it waited for. `blocking` waits until it exits.
fn reap(pid: i32, blocking: bool) -> Result<Option<(std::process::ExitStatus, f64)>, NativeError> {
    let mut status: libc::c_int = 0;
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let flags = if blocking { 0 } else { libc::WNOHANG };
    loop {
        // The owned status and rusage are written only for this exact child.
        let result = unsafe { libc::wait4(pid, &mut status, flags, &mut usage) };
        if result == pid {
            let seconds = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1e6;
            let cpu = seconds(usage.ru_utime) + seconds(usage.ru_stime);
            return Ok(Some((std::process::ExitStatus::from_raw(status), cpu)));
        }
        if result == 0 {
            return Ok(None);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(host(format!("cannot wait for a build step: {error}")));
        }
    }
}

/// Live members of the group that still have a task (zombies have none),
/// with their resident bytes and CPU seconds.
fn live_tasks(group: i32, unit: f64) -> Vec<(i32, u64, f64)> {
    members(group)
        .into_iter()
        .filter_map(|pid| task(pid, unit).map(|(bytes, seconds)| (pid, bytes, seconds)))
        .collect()
}

fn signal_group(group: i32, signal: libc::c_int) {
    // killpg reads no memory; a vanished group is not an error here.
    unsafe {
        libc::killpg(group, signal);
    }
}

/// TERM, grace, KILL, then wait until the group is empty. `reaped` tells
/// whether the step's own process was already reaped.
fn settle(pid: i32, mut reaped: bool, unit: f64) -> Result<(), NativeError> {
    let group = pid;
    signal_group(group, libc::SIGTERM);
    let grace = Instant::now() + TERM_GRACE;
    while Instant::now() < grace {
        if !reaped {
            reaped = reap(pid, false)?.is_some();
        }
        if reaped && live_tasks(group, unit).is_empty() {
            return Ok(());
        }
        std::thread::sleep(SAMPLE);
    }
    signal_group(group, libc::SIGKILL);
    if !reaped {
        reap(pid, true)?;
    }
    let end = Instant::now() + SETTLE_LIMIT;
    while !live_tasks(group, unit).is_empty() {
        if Instant::now() >= end {
            return Err(host(
                "the build's process group could not be settled after KILL",
            ));
        }
        signal_group(group, libc::SIGKILL);
        std::thread::sleep(SAMPLE);
    }
    Ok(())
}

/// Run one step to completion or refusal. On success the remaining limits are
/// reduced by what the step used.
pub fn run(
    command: &StepCommand,
    remaining: &mut Remaining,
    staging_root: &Path,
    cancel: &AtomicBool,
) -> Result<StepReport, NativeError> {
    if Instant::now() >= remaining.deadline {
        return Err(limit(
            "elapsed_seconds",
            "the deadline",
            "the remaining time",
        ));
    }
    let stdout = File::create(&command.stdout)
        .map_err(|error| host(format!("cannot open the step log: {error}")))?;
    let stderr = File::create(&command.stderr)
        .map_err(|error| host(format!("cannot open the step log: {error}")))?;
    let cpu_limit = remaining.cpu_seconds.ceil().max(1.0) as libc::rlim_t;
    let file_limit = remaining.staging_bytes as libc::rlim_t;
    let mut process = Command::new(&command.program);
    process
        .args(&command.arguments)
        .current_dir(&command.cwd)
        .env_clear()
        .envs(
            command
                .environment
                .iter()
                .map(|(name, value)| (name, value)),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .process_group(0);
    // Runs in the child between fork and exec: only setrlimit, which is
    // async-signal-safe, on stack values.
    unsafe {
        process.pre_exec(move || {
            let cpu = libc::rlimit {
                rlim_cur: cpu_limit,
                rlim_max: cpu_limit.saturating_add(1),
            };
            let size = libc::rlimit {
                rlim_cur: file_limit,
                rlim_max: file_limit,
            };
            if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0
                || libc::setrlimit(libc::RLIMIT_FSIZE, &size) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let started = Instant::now();
    let child = process
        .spawn()
        .map_err(|error| host(format!("cannot start step {}: {error}", command.key)))?;
    let pid = child.id() as i32;
    // The step is reaped with wait4 below, which also reports its CPU time.
    drop(child);
    let unit = timebase();
    let mut seen: BTreeSet<i32> = BTreeSet::from([pid]);
    let mut peak_memory = 0u64;
    let mut peak_concurrent = 0u64;
    let mut ticks = 0u64;
    let mut reaped: Option<(std::process::ExitStatus, f64)> = None;
    let (status, cpu) = loop {
        if reaped.is_none() {
            reaped = reap(pid, false)?;
        }
        let live = live_tasks(pid, unit);
        seen.extend(live.iter().map(|(member, _, _)| *member));
        let resident: u64 = live.iter().map(|(_, bytes, _)| *bytes).sum();
        let live_cpu: f64 = live.iter().map(|(_, _, seconds)| *seconds).sum();
        peak_memory = peak_memory.max(resident);
        peak_concurrent = peak_concurrent.max(live.len() as u64);
        let used_cpu = reaped.map_or(0.0, |(_, cpu)| cpu) + live_cpu;
        let breach = if cancel.load(Ordering::Acquire) {
            Some(NativeError::new(
                NativeReason::BuildFailed,
                "the build was cancelled",
            ))
        } else if seen.len() as u64 > remaining.processes {
            Some(limit("processes", seen.len(), remaining.processes))
        } else if live.len() as u64 > remaining.concurrent {
            Some(limit(
                "concurrent_processes",
                live.len(),
                remaining.concurrent,
            ))
        } else if used_cpu > remaining.cpu_seconds {
            Some(limit(
                "cpu_seconds",
                format!("{used_cpu:.1}"),
                format!("{:.1}", remaining.cpu_seconds),
            ))
        } else if resident > remaining.memory_bytes {
            Some(limit("memory_bytes", resident, remaining.memory_bytes))
        } else if Instant::now() >= remaining.deadline {
            Some(limit(
                "elapsed_seconds",
                "the deadline",
                "the remaining time",
            ))
        } else {
            let logs = file_size(&command.stdout) + file_size(&command.stderr);
            let staging = if ticks.is_multiple_of(10) {
                tree_size(staging_root)
            } else {
                0
            };
            if logs > remaining.log_bytes {
                Some(limit("log_bytes", logs, remaining.log_bytes))
            } else if staging > remaining.staging_bytes {
                Some(limit("staging_bytes", staging, remaining.staging_bytes))
            } else {
                None
            }
        };
        if let Some(error) = breach {
            settle(pid, reaped.is_some(), unit)?;
            return Err(error);
        }
        if let Some((status, cpu)) = reaped {
            if !live.is_empty() {
                // A descendant may still be exiting; give it one grace sample.
                std::thread::sleep(SAMPLE * 5);
                let still = live_tasks(pid, unit);
                if !still.is_empty() {
                    settle(pid, true, unit)?;
                    return Err(NativeError::new(
                        NativeReason::BuildFailed,
                        format!(
                            "step {} left {} process(es) running after it exited; escaped processes violate native-host-v1",
                            command.key,
                            still.len()
                        ),
                    ));
                }
            }
            break (status, cpu);
        }
        ticks += 1;
        std::thread::sleep(SAMPLE);
    };
    if cpu > remaining.cpu_seconds {
        return Err(limit(
            "cpu_seconds",
            format!("{cpu:.1}"),
            format!("{:.1}", remaining.cpu_seconds),
        ));
    }
    let logs = file_size(&command.stdout) + file_size(&command.stderr);
    if logs > remaining.log_bytes {
        return Err(limit("log_bytes", logs, remaining.log_bytes));
    }
    let processes = seen.len() as u64;
    remaining.processes = remaining.processes.saturating_sub(processes);
    remaining.cpu_seconds -= cpu;
    remaining.log_bytes -= logs;
    Ok(StepReport {
        key: command.key.clone(),
        exit_code: status.code(),
        signal: status.signal(),
        cpu_seconds: cpu,
        peak_memory_bytes: peak_memory,
        processes,
        peak_concurrent,
        elapsed_seconds: started.elapsed().as_secs_f64(),
    })
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}
