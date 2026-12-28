use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

const CHECK_EVERY: Duration = Duration::from_secs(10);
/// why: a thread is briefly idle between turns, which must not let the machine fall asleep.
const LINGER: Duration = Duration::from_secs(120);

#[cfg(target_os = "macos")]
fn spawn_inhibitor() -> std::io::Result<Child> {
    Command::new("/usr/bin/caffeinate")
        .args(["-i", "-s", "-w", &std::process::id().to_string()])
        .kill_on_drop(true)
        .spawn()
}

#[cfg(target_os = "linux")]
fn spawn_inhibitor() -> std::io::Result<Child> {
    Command::new("systemd-inhibit")
        .args([
            "--what=idle:sleep",
            "--who=roger",
            "--why=Running coding agents",
            "--mode=block",
            "cat",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
}

struct AwakeChild(Child);

impl AwakeChild {
    fn is_running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }

    async fn stop(mut self) {
        let _ = self.0.stdin.take();
        let _ = self.0.kill().await;
    }
}

impl Drop for AwakeChild {
    fn drop(&mut self) {
        let _ = self.0.stdin.take();
        let _ = self.0.start_kill();
        let _ = self.0.try_wait();
    }
}

pub fn spawn_keep_awake(busy: impl Fn() -> bool + Send + 'static) -> Option<JoinHandle<()>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        Some(tokio::spawn(watch(
            busy,
            CHECK_EVERY,
            LINGER,
            spawn_inhibitor,
        )))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = busy;
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn watch(
    busy: impl Fn() -> bool,
    check_every: Duration,
    linger: Duration,
    start: impl Fn() -> std::io::Result<Child>,
) {
    let mut awake: Option<AwakeChild> = None;
    let mut last_busy = None;
    loop {
        let now = tokio::time::Instant::now();
        if busy() {
            last_busy = Some(now);
        }
        let wanted = last_busy.is_some_and(|at| now - at < linger);
        let running = awake.as_mut().is_some_and(AwakeChild::is_running);
        if wanted && !running {
            if let Some(stale) = awake.take() {
                stale.stop().await;
            }
            match start() {
                Ok(child) => awake = Some(AwakeChild(child)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("[keep-awake] inhibitor unavailable; disabling keep-awake: {e}");
                    return;
                }
                Err(e) => {
                    eprintln!("[keep-awake] cannot keep this machine awake: {e}");
                }
            }
        } else if !wanted {
            if let Some(child) = awake.take() {
                child.stop().await;
            }
        }
        tokio::time::sleep(check_every).await;
    }
}
