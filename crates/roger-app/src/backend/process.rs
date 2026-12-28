//! why: the backend is handed to the next run of this app, so its threads keep running.

use super::crash_reports::{BackendLog, ProcessOutput};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::io::{Error, Read, Write};
use std::mem::size_of;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::ExitStatus;
use std::time::Duration;
use tokio::process::{Child, ChildStderr, ChildStdout};

// why: an environment variable's value can be read by other processes, so it only names a socket.
const HANDOVER_ENV: &str = "ROGER_DEV_HANDOVER_FD";
const EXIT_POLL: Duration = Duration::from_millis(50);

pub struct Running {
    process: Process,
    /// why: the backend stops itself when this closes, which also covers this app crashing.
    stdin: Option<OwnedFd>,
    captured: Option<Captured>,
}

struct Captured {
    output: ProcessOutput,
    // why: the readers own the pipes, and a handover needs them too.
    stdout: OwnedFd,
    stderr: OwnedFd,
}

enum Process {
    Started(Child),
    Inherited(InheritedProcess),
}

/// why: still a child of this process, though the program that ran in it before started it.
struct InheritedProcess {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
}

impl InheritedProcess {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            let mut raw = 0;
            // SAFETY: `raw` outlives the call, and this child is waited for nowhere else.
            match unsafe { libc::waitpid(self.pid, &mut raw, libc::WNOHANG) } {
                0 => {}
                -1 => return Err(Error::last_os_error()),
                _ => self.status = Some(ExitStatus::from_raw(raw)),
            }
        }
        Ok(self.status)
    }

    async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            tokio::time::sleep(EXIT_POLL).await;
        }
    }
}

impl Running {
    pub fn started(mut child: Child, capture: Option<&BackendLog>) -> Result<Self> {
        let stdin = child
            .stdin
            .take()
            .context("the backend has no stdin")?
            .into_owned_fd()
            .context("failed to keep the backend's stdin")?;
        let captured = match capture {
            Some(log) => {
                let stdout = child.stdout.take().context("the backend has no stdout")?;
                let stderr = child.stderr.take().context("the backend has no stderr")?;
                Some(Captured::new(log, stdout, stderr)?)
            }
            None => None,
        };
        Ok(Self {
            process: Process::Started(child),
            stdin: Some(stdin),
            captured,
        })
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        match &mut self.process {
            Process::Started(child) => child.try_wait(),
            Process::Inherited(process) => process.try_wait(),
        }
    }

    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        match &mut self.process {
            Process::Started(child) => child.wait().await,
            Process::Inherited(process) => process.wait().await,
        }
    }

    pub async fn stop(mut self, grace: Duration) -> std::io::Result<()> {
        drop(self.stdin.take());
        if tokio::time::timeout(grace, self.wait()).await.is_ok() {
            return Ok(());
        }
        match &mut self.process {
            Process::Started(child) => child.kill().await,
            Process::Inherited(process) => {
                // SAFETY: the child was not waited for yet, so its pid cannot belong to another process.
                if unsafe { libc::kill(process.pid, libc::SIGKILL) } == -1 {
                    return Err(Error::last_os_error());
                }
                process.wait().await.map(drop)
            }
        }
    }

    pub fn into_output(self) -> Option<ProcessOutput> {
        self.captured.map(|captured| captured.output)
    }
}

impl Captured {
    fn new(log: &BackendLog, stdout: ChildStdout, stderr: ChildStderr) -> Result<Self> {
        let keep = |pipe: &dyn AsFd| {
            pipe.as_fd()
                .try_clone_to_owned()
                .context("failed to keep the backend's output")
        };
        Ok(Self {
            stdout: keep(&stdout)?,
            stderr: keep(&stderr)?,
            output: log.capture(stdout, stderr),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestartGuard {
    pub consecutive_auto_restarts: u32,
    pub last_auto_restart_unix: u64,
    pub last_app_mtime_nanos: Option<u128>,
}

pub struct Handover {
    pub token: String,
    pub stale_backend_files: Vec<String>,
    pub ui: Option<String>,
    /// why: absent when someone else started the backend.
    pub running: Option<Running>,
    pub guard: RestartGuard,
}

#[derive(Serialize, Deserialize)]
struct Message {
    token: String,
    stale_backend_files: Vec<String>,
    ui: Option<String>,
    process: Option<InheritedFds>,
    #[serde(default)]
    guard: RestartGuard,
}

#[derive(Serialize, Deserialize)]
struct InheritedFds {
    pid: libc::pid_t,
    stdin: RawFd,
    stdout: RawFd,
    stderr: RawFd,
}

impl Handover {
    /// why: only returns when the restart failed, and the backend then stops with `self`.
    pub fn restart_app(self) -> Result<Infallible> {
        let exe = std::env::current_exe().context("failed to locate the running app")?;
        let process = match &self.running {
            Some(running) => Some(running.inheritable_fds()?),
            None => None,
        };
        let message = serde_json::to_vec(&Message {
            token: self.token,
            stale_backend_files: self.stale_backend_files,
            ui: self.ui,
            process,
            guard: self.guard,
        })?;
        let reader = hold(&message)?;
        set_inheritable(reader.as_raw_fd(), true)?;
        let error = std::process::Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .env(HANDOVER_ENV, reader.as_raw_fd().to_string())
            .exec();
        Err(error).with_context(|| format!("failed to restart {}", exe.display()))
    }
}

impl Running {
    fn inheritable_fds(&self) -> Result<InheritedFds> {
        let pid = match &self.process {
            Process::Started(child) => child.id().context("the backend has exited")? as libc::pid_t,
            Process::Inherited(process) => process.pid,
        };
        let stdin = self.stdin.as_ref().context("the backend is stopping")?;
        let captured = self
            .captured
            .as_ref()
            .context("the backend's output is not captured")?;
        let fds = InheritedFds {
            pid,
            stdin: stdin.as_raw_fd(),
            stdout: captured.stdout.as_raw_fd(),
            stderr: captured.stderr.as_raw_fd(),
        };
        for fd in [fds.stdin, fds.stdout, fds.stderr] {
            set_inheritable(fd, true)?;
        }
        Ok(fds)
    }
}

pub struct ReceivedHandover(Message);

impl ReceivedHandover {
    pub fn from_env() -> Result<Option<Self>> {
        let Ok(fd) = std::env::var(HANDOVER_ENV) else {
            return Ok(None);
        };
        std::env::remove_var(HANDOVER_ENV);
        let fd = fd
            .parse()
            .with_context(|| format!("invalid {HANDOVER_ENV} '{fd}'"))?;
        let mut message = Vec::new();
        UnixStream::from(take_inherited(fd)?)
            .read_to_end(&mut message)
            .context("failed to read the handover")?;
        let message = serde_json::from_slice(&message).context("the handover is not readable")?;
        Ok(Some(Self(message)))
    }

    pub fn token(&self) -> &str {
        &self.0.token
    }

    pub fn ui(&self) -> Option<&str> {
        self.0.ui.as_deref()
    }

    pub fn guard(&self) -> &RestartGuard {
        &self.0.guard
    }

    /// why: needs a Tokio runtime for the backend's output.
    pub fn accept(self, log: &BackendLog) -> Result<Handover> {
        let running = match self.0.process {
            Some(fds) => {
                let stdin = take_inherited(fds.stdin)?;
                let stdout = std::process::ChildStdout::from(take_inherited(fds.stdout)?);
                let stderr = std::process::ChildStderr::from(take_inherited(fds.stderr)?);
                Some(Running {
                    process: Process::Inherited(InheritedProcess {
                        pid: fds.pid,
                        status: None,
                    }),
                    stdin: Some(stdin),
                    captured: Some(Captured::new(
                        log,
                        ChildStdout::from_std(stdout)?,
                        ChildStderr::from_std(stderr)?,
                    )?),
                })
            }
            None => None,
        };
        Ok(Handover {
            token: self.0.token,
            stale_backend_files: self.0.stale_backend_files,
            ui: None,
            running,
            guard: self.0.guard,
        })
    }
}

// why: nobody reads until that program runs, and a pipe blocks its writer after a few kilobytes.
// A socket stays in memory, so unsent text never reaches the disk.
fn hold(message: &[u8]) -> Result<UnixStream> {
    let (reader, mut writer) =
        UnixStream::pair().context("failed to open the handover socket")?;
    let room = libc::c_int::try_from(message.len() + 64 * 1024)
        .context("the handover is too large")?;
    for (socket, option) in [(&writer, libc::SO_SNDBUF), (&reader, libc::SO_RCVBUF)] {
        // SAFETY: the socket is open, and `room` is a c_int of the length given.
        let set = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                std::ptr::from_ref(&room).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if set == -1 {
            return Err(Error::last_os_error()).context("the handover is too large to hold");
        }
    }
    writer
        .set_nonblocking(true)
        .context("failed to set up the handover socket")?;
    writer
        .write_all(message)
        .context("the handover did not fit in its socket")?;
    Ok(reader)
}

fn take_inherited(fd: RawFd) -> Result<OwnedFd> {
    // why: a child that also held the backend's stdin would keep the backend running after this app.
    set_inheritable(fd, false)?;
    // SAFETY: the descriptor is open, or the call above had failed, and the handover names it once.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn set_inheritable(fd: RawFd, inheritable: bool) -> Result<()> {
    let flags = if inheritable { 0 } else { libc::FD_CLOEXEC };
    // SAFETY: only changes a flag of the descriptor, and fails when it is not open.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags) } == -1 {
        return Err(Error::last_os_error()).context("failed to pass on a file descriptor");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_unsent_message_is_held_until_someone_reads_it() {
        let message = vec![b'x'; 4 * 1024 * 1024];
        let mut read = Vec::new();
        hold(&message).unwrap().read_to_end(&mut read).unwrap();
        assert_eq!(read, message);
    }
}
