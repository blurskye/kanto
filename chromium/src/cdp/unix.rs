//! Chromium reads fd 3 and writes fd 4. Both parent ends and the original
//! child ends are close-on-exec; only the two dup2 destinations survive.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};

use super::PIPE_SWITCH;

pub(super) struct Process(Child);

impl Process {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn id(&self) -> u32 {
        self.0.id()
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Never signal a pid after reaping it. The new process group also
        // covers helpers still using the browser's group on forced shutdown.
        if let Ok(None) = self.0.try_wait() {
            let pid = self.0.id() as libc::pid_t;
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

// Move both sources out of the destination range before fork. In particular,
// fd 3 can already be a source with FD_CLOEXEC, which dup2(3, 3) would leave set.
fn exec_fd(source: &impl AsRawFd) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::fcntl(source.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 5) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(super) fn spawn(
    executable: &Path,
    args: &[OsString],
    input: io::PipeReader,
    output: io::PipeWriter,
) -> io::Result<Process> {
    let read = exec_fd(&input)?;
    let write = exec_fd(&output)?;
    let mut command = Command::new(executable);
    command
        .arg(PIPE_SWITCH)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // The daemon already bounds and drains helper diagnostics. Loader and
        // sandbox failures happen before the first CDP response.
        .stderr(Stdio::inherit())
        .process_group(0);
    // Only async-signal-safe calls between fork and exec. The closure owns
    // both descriptors until spawn returns, including on an exec failure.
    unsafe {
        command.pre_exec(move || {
            libc::umask(0o077);
            if libc::dup2(read.as_raw_fd(), 3) < 0 || libc::dup2(write.as_raw_fd(), 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().map(Process)
}
