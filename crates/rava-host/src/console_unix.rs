//! Console descriptor boundary: duplicate ownership, terminal query and SIGPIPE.
//! Owned duplicates close on exec. Darwin's per-descriptor suppression leaves
//! the process signal disposition and the launcher's descriptors unchanged.
#![allow(unsafe_code)]
use crate::console::{Issue, TerminalInfo};
use std::{
    fs::File,
    os::fd::{AsRawFd, FromRawFd},
};
// Darwin SDK sys/fcntl.h; libc 0.2.189 does not export this constant.
#[cfg(target_os = "macos")]
const F_SETNOSIGPIPE: libc::c_int = 73;
pub(crate) fn duplicate(fd: i32, writing: bool) -> Result<File, Issue> {
    // SAFETY: fcntl returns a new owned descriptor, or -1 without ownership.
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if duplicate < 0 {
        return Err(Issue::Unavailable);
    }
    // SAFETY: this fresh descriptor is owned exclusively by the returned File.
    let file = unsafe { File::from_raw_fd(duplicate) };
    #[cfg(target_os = "macos")]
    if writing {
        // SAFETY: this sets a flag on our live duplicate, without a pointer.
        if unsafe { libc::fcntl(file.as_raw_fd(), F_SETNOSIGPIPE, 1) } < 0 {
            return Err(Issue::Unavailable);
        }
    }
    #[cfg(not(target_os = "macos"))]
    if writing {
        // This increment qualifies macOS console writes. Other targets refuse
        // before publishing a writer until a per-call SIGPIPE boundary is added.
        return Err(Issue::Unavailable);
    }
    Ok(file)
}
pub(crate) fn terminal(fd: i32) -> Result<TerminalInfo, Issue> {
    let file = duplicate(fd, false)?;
    // SAFETY: the owned descriptor is live; isatty has no output pointer.
    let terminal = unsafe { libc::isatty(file.as_raw_fd()) } == 1;
    if !terminal {
        return Ok(TerminalInfo::default());
    }
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes exactly one winsize to a live local allocation.
    let status = unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
    Ok(TerminalInfo {
        terminal,
        columns: (status == 0 && size.ws_col > 0).then_some(size.ws_col as usize),
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn real_terminal_width_and_nonterminal_are_distinguished() {
        let mut master = -1;
        let mut slave = -1;
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 117,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty writes two fresh descriptors and reads the initialized size.
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut size,
                )
            },
            0
        );
        // SAFETY: ownership transfers once for both fresh descriptors.
        let (_master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        assert_eq!(
            terminal(slave.as_raw_fd()).unwrap(),
            TerminalInfo {
                terminal: true,
                columns: Some(117)
            }
        );
        let file = File::open("/dev/null").unwrap();
        assert_eq!(terminal(file.as_raw_fd()).unwrap(), TerminalInfo::default());
        assert_eq!(terminal(-1), Err(Issue::Unavailable));
    }
    #[test]
    fn broken_pipe_survives_default_sigpipe_disposition() {
        const CHILD: &str = "RAVA_CONSOLE_SIGPIPE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "console_unix::tests::broken_pipe_survives_default_sigpipe_disposition",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            return;
        }
        // SAFETY: this isolated subprocess deliberately restores the process default.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        }
        let mut pair = [-1; 2];
        // SAFETY: pipe writes exactly two descriptors into this initialized array.
        assert_eq!(unsafe { libc::pipe(pair.as_mut_ptr()) }, 0);
        // SAFETY: each fresh descriptor is transferred exactly once.
        let (reader, writer) = unsafe { (File::from_raw_fd(pair[0]), File::from_raw_fd(pair[1])) };
        let mut protected = duplicate(writer.as_raw_fd(), true).unwrap();
        drop(reader);
        assert_eq!(
            protected.write(b"x").unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }
}
