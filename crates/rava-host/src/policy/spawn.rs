//! `rava launch`: starts a program with the launch policy the launcher validated, on an
//! inherited descriptor, so a later edit to the policy file cannot change what it receives.
//! The only unsafe call is the async-signal-safe `dup2`/`close` in `pre_exec`, the same
//! descriptor boundary the test process uses.
#![allow(unsafe_code)]
use std::{
    ffi::OsString,
    io::{self, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Command, ExitStatus},
};

/// The descriptor a launched program reads its policy from.
pub const POLICY_DESCRIPTOR: i32 = 3;

/// Runs `program` with `--grants-fd 3` and the given arguments, writing `policy` to it.
pub fn launch(program: &Path, policy: &[u8], arguments: &[OsString]) -> io::Result<ExitStatus> {
    let (reader, mut writer) = crate::test_process::pipe()?;
    let inherited = crate::test_process::duplicate(reader.as_raw_fd())?;
    let source = inherited.as_raw_fd();
    let mut command = Command::new(program);
    command
        .arg("--grants-fd")
        .arg(POLICY_DESCRIPTOR.to_string())
        .args(arguments);
    // The duplicate lies above the inherited range; dup2 clears close-on-exec on the target.
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(source, POLICY_DESCRIPTOR) < 0 {
                return Err(io::Error::last_os_error());
            }
            libc::close(source);
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    drop(inherited);
    drop(reader);
    // A program that exits before reading closes the pipe; its status still reports why.
    match writer.write_all(policy) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        _ => {}
    }
    drop(writer);
    child.wait()
}
