use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

const CHECK_EVERY: Duration = Duration::from_secs(10);
/// why: a thread is briefly idle between turns, which must not let the Mac fall asleep.
const LINGER: Duration = Duration::from_secs(120);

pub fn spawn_keep_awake(busy: impl Fn() -> bool + Send + 'static) -> Option<JoinHandle<()>> {
    cfg!(target_os = "macos").then(|| {
        tokio::spawn(watch(busy, CHECK_EVERY, LINGER, || {
            Command::new("/usr/bin/caffeinate")
                .args(["-i", "-s", "-w", &std::process::id().to_string()])
                .kill_on_drop(true)
                .spawn()
        }))
    })
}

async fn watch(
    busy: impl Fn() -> bool,
    check_every: Duration,
    linger: Duration,
    start: impl Fn() -> std::io::Result<Child>,
) {
    let mut awake: Option<Child> = None;
    let mut last_busy = None;
    loop {
        let now = tokio::time::Instant::now();
        if busy() {
            last_busy = Some(now);
        }
        let wanted = last_busy.is_some_and(|at| now - at < linger);
        let running = match awake.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if wanted && !running {
            awake = start()
                .inspect_err(|e| eprintln!("[keep-awake] cannot keep this Mac awake: {e}"))
                .ok();
        } else if !wanted {
            awake = None;
        }
        tokio::time::sleep(check_every).await;
    }
}
