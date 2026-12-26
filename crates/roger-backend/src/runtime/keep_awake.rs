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

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    async fn until(what: &str, check: impl Fn() -> bool) {
        for _ in 0..500 {
            if check() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never happened: {what}");
    }

    #[tokio::test]
    async fn stays_awake_through_short_gaps_and_stops_when_work_ends() {
        let busy = Arc::new(AtomicBool::new(false));
        let starts = Arc::new(AtomicUsize::new(0));
        let pid = Arc::new(Mutex::new(0));
        let watcher = {
            let (busy, starts, pid) = (busy.clone(), starts.clone(), pid.clone());
            tokio::spawn(watch(
                move || busy.load(Ordering::SeqCst),
                Duration::from_millis(10),
                Duration::from_millis(600),
                move || {
                    let child = Command::new("/bin/sleep")
                        .arg("60")
                        .stdin(Stdio::null())
                        .kill_on_drop(true)
                        .spawn()?;
                    *pid.lock().unwrap() = child.id().unwrap();
                    starts.fetch_add(1, Ordering::SeqCst);
                    Ok(child)
                },
            ))
        };
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(starts.load(Ordering::SeqCst), 0);

        busy.store(true, Ordering::SeqCst);
        until("it starts", || starts.load(Ordering::SeqCst) == 1).await;
        let held = *pid.lock().unwrap();
        busy.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(alive(held));
        busy.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1);

        busy.store(false, Ordering::SeqCst);
        until("it stops", || !alive(held)).await;
        watcher.abort();
    }
}
