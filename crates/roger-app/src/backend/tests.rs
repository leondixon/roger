use super::*;
use roger_core::{DevBackendState, DevBuildTarget};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("roger_app_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn script(&self, body: &str) -> PathBuf {
        let path = self.0.join("roger-backend");
        std::fs::write(&path, format!("#!/bin/sh\necho $$ >> '{}'\n{body}\n", self.pids_path().display())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn fake_backend(&self) -> PathBuf {
        self.script(&format!(
            "FAKE_REPORTS='{}' exec '{}' --exact backend::tests::fake_backend_process --nocapture",
            self.reports_path().display(),
            std::env::current_exe().unwrap().display()
        ))
    }

    fn reports_path(&self) -> PathBuf {
        self.0.join("reports")
    }

    fn reports(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.reports_path())
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn pids_path(&self) -> PathBuf {
        self.0.join("pids")
    }

    fn pids(&self) -> Vec<String> {
        std::fs::read_to_string(self.pids_path())
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// why: a plain pass unless `Scratch::fake_backend` started it.
#[test]
fn fake_backend_process() {
    let Some(reports) = std::env::var_os("FAKE_REPORTS") else {
        return;
    };
    assert_eq!(std::env::var("ROGER_EXIT_WITH_LAUNCHER").unwrap(), "1");
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        std::process::exit(0);
    });
    let port = std::env::var("ROGER_PORT").unwrap().parse().unwrap();
    serve(
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap(),
        &std::env::var("ROGER_AUTH_TOKEN").unwrap(),
        Some(Path::new(&reports)),
    );
}

fn serve(listener: TcpListener, token: &str, reports: Option<&Path>) {
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let lines: Vec<String> = reader
            .by_ref()
            .lines()
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .collect();
        let Some(request) = lines.first() else {
            continue;
        };
        if request.starts_with("GET /panic") {
            println!("about to fail with token={token}");
            panic!("the fake backend was told to");
        }
        let authorized = lines.iter().any(|l| l.ends_with(&format!("Bearer {token}")));
        if let (true, Some(reports)) = (request.contains("/api/dev/error-reports"), reports) {
            assert!(authorized);
            let length = lines
                .iter()
                .find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse().ok())
                .unwrap();
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            body.push(b'\n');
            let mut file = std::fs::File::options()
                .create(true)
                .append(true)
                .open(reports)
                .unwrap();
            file.write_all(&body).unwrap();
        }
        let (status, body) = if request.contains(" /api/health ") || authorized {
            ("200 OK", r#"{"paused_orchestrator_tasks":["a","b"]}"#)
        } else {
            ("401 Unauthorized", "{}")
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn options(port: u16, binary: &Path) -> BackendOptions {
    BackendOptions {
        port,
        token: None,
        binaries: vec![binary.to_path_buf()],
        dev_root: None,
    }
}

fn listening(port: u16) -> bool {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill(pid: &str) {
    let status = std::process::Command::new("kill").args(["-9", pid]).status();
    assert!(status.unwrap().success());
}

#[test]
fn starts_a_backend_restarts_it_when_it_dies_and_stops_it_at_the_end() {
    let scratch = Scratch::new("restart");
    let port = free_port();
    let backend = BackendHandle::start(options(port, &scratch.fake_backend())).unwrap();
    assert_eq!(backend.url(), format!("http://127.0.0.1:{port}"));
    assert_eq!(backend.token().len(), 64);

    for started in 1..=MAX_RESTARTS as usize {
        kill(&scratch.pids()[started - 1]);
        wait_until("a restart", || scratch.pids().len() == started + 1 && listening(port));
    }
    kill(scratch.pids().last().unwrap());
    wait_until("the last backend to go", || !listening(port));
    std::thread::sleep(RESTART_DELAY * 2);
    assert_eq!(scratch.pids().len(), 1 + MAX_RESTARTS as usize);
    drop(backend);

    let backend = BackendHandle::start(options(port, &scratch.fake_backend())).unwrap();
    assert!(listening(port));
    drop(backend);
    assert!(!listening(port));
}

fn apply_events(backend: &BackendHandle, state: &mut AppState) {
    while let Some(event) = backend.try_event() {
        event.apply(state);
    }
}

fn wait_until_stopped(backend: &BackendHandle, state: &mut AppState) -> String {
    wait_until("the app to hear that the backend stopped", || {
        apply_events(backend, state);
        state.backend_stopped().is_some()
    });
    state.backend_stopped().unwrap().to_string()
}

#[test]
fn a_backend_that_ran_healthily_is_restarted_however_often_it_dies() {
    let scratch = Scratch::new("healthy");
    let port = free_port();
    let healthy = Duration::from_millis(100);
    let _backend =
        BackendHandle::start_with(options(port, &scratch.fake_backend()), healthy).unwrap();
    for started in 1..=MAX_RESTARTS as usize + 2 {
        std::thread::sleep(healthy * 6);
        kill(&scratch.pids()[started - 1]);
        wait_until("a restart", || scratch.pids().len() == started + 1 && listening(port));
    }
}

#[test]
fn says_it_gave_up_after_rapid_crashes_and_restarts_when_asked() {
    let scratch = Scratch::new("gave_up");
    let port = free_port();
    let backend = BackendHandle::start(options(port, &scratch.fake_backend())).unwrap();
    let mut state = AppState::demo();
    let crash = |run: usize| {
        kill(&scratch.pids()[run - 1]);
        wait_until("a restart", || scratch.pids().len() == run + 1 && listening(port));
    };
    let limit = MAX_RESTARTS as usize;
    for run in 1..=limit {
        crash(run);
        apply_events(&backend, &mut state);
        assert_eq!(state.backend_stopped(), None);
    }
    kill(&scratch.pids()[limit]);
    let reason = wait_until_stopped(&backend, &mut state);
    assert!(reason.contains("crash"), "{reason}");
    assert_eq!(scratch.pids().len(), limit + 1);

    backend.restart_backend();
    wait_until("the backend to come back", || {
        scratch.pids().len() == limit + 2 && listening(port)
    });
    crash(limit + 2);
    apply_events(&backend, &mut state);
    assert_eq!(state.backend_stopped(), None);
}

#[test]
fn says_it_gave_up_at_once_when_there_is_no_backend_left_to_watch() {
    let scratch = Scratch::new("gone");
    let port = free_port();
    let binary = scratch.fake_backend();
    let backend = BackendHandle::start(options(port, &binary)).unwrap();
    let mut state = AppState::demo();
    std::fs::remove_file(&binary).unwrap();
    kill(&scratch.pids()[0]);
    let reason = wait_until_stopped(&backend, &mut state);
    assert!(reason.contains("not found"), "{reason}");

    state.set_backend_stopped(None);
    backend.restart_backend();
    let reason = wait_until_stopped(&backend, &mut state);
    assert!(reason.contains("not found"), "{reason}");

    scratch.fake_backend();
    backend.restart_backend();
    wait_until("the backend to come back", || {
        apply_events(&backend, &mut state);
        listening(port) && state.backend_stopped().is_none()
    });
}

#[test]
fn says_it_gave_up_only_when_no_more_retries_are_coming() {
    let scratch = Scratch::new("exits_early");
    let port = free_port();
    let backend = BackendHandle::start(options(port, &scratch.fake_backend())).unwrap();
    let mut state = AppState::demo();
    scratch.script("exit 3");
    kill(&scratch.pids()[0]);
    wait_until_stopped(&backend, &mut state);
    assert_eq!(scratch.pids().len(), 1 + MAX_RESTARTS as usize);
}

#[test]
fn reuses_a_running_backend_and_leaves_it_running() {
    let scratch = Scratch::new("reuse");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || serve(listener, "theirs", None));

    let with_token = |token: Option<&str>| {
        BackendHandle::start(BackendOptions {
            token: token.map(str::to_string),
            ..options(port, &scratch.fake_backend())
        })
    };
    drop(with_token(Some("theirs")).unwrap());
    let error = with_token(None).err().unwrap().to_string();
    assert!(error.contains("different token"), "{error}");
    assert!(scratch.pids().is_empty());
    assert!(listening(port));
}

#[test]
fn says_why_a_backend_could_not_be_started() {
    let scratch = Scratch::new("broken");
    let error = |binary: &Path| {
        BackendHandle::start(options(free_port(), binary))
            .err()
            .unwrap()
            .to_string()
    };
    let missing = error(&scratch.0.join("missing"));
    assert!(missing.contains("cargo build -p roger-backend"), "{missing}");
    let broken = error(&scratch.script("exit 3"));
    assert!(broken.contains("exit status: 3"), "{broken}");
}

#[test]
fn a_failed_dev_build_keeps_the_backend_and_reports_the_error() {
    let scratch = Scratch::new("dev");
    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(scratch.0.clone()),
        ..options(port, &scratch.fake_backend())
    })
    .unwrap();
    let mut state = AppState::demo();
    backend.try_event().unwrap().apply(&mut state);
    assert!(state.dev_backend_status.enabled);

    backend.reload_dev(DevBuildTarget::Backend);
    wait_until("the build to fail", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        state.dev_backend_status.state == DevBackendState::Error
    });
    let toast = state.status_toast.unwrap();
    assert!(toast.contains("Cargo.toml"), "{toast}");
    assert_eq!(scratch.pids().len(), 1);
    assert!(listening(port));
}

#[test]
fn dev_mode_reports_backend_crashes_and_app_panics_once_the_backend_is_back() {
    let scratch = Scratch::new("reports");
    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(scratch.0.clone()),
        ..options(port, &scratch.fake_backend())
    })
    .unwrap();
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.write_all(b"GET /panic HTTP/1.1\r\n\r\n").unwrap();
    wait_until("the crash", || !listening(port));
    assert!(scratch.reports().is_empty());
    let _ = std::thread::spawn(|| panic!("the app was told to")).join();
    wait_until("both reports", || scratch.reports().len() == 2);

    let reports = scratch.reports();
    let report = |source: &str| reports.iter().find(|r| r["source"] == source).unwrap();
    let crash = report("backend_crash");
    let message = crash["message"].as_str().unwrap();
    assert!(message.starts_with("Backend exited unexpectedly (exit status: 101): panicked at "));
    assert!(message.ends_with("the fake backend was told to"), "{message}");
    assert!(crash["stack"].as_str().unwrap().contains("src/backend/tests.rs:"));
    assert!(!crash.to_string().contains(backend.token()));
    assert!(crash["backend_log"].to_string().contains("token=[redacted]"));

    let panic = report("app_panic");
    assert!(panic["message"].as_str().unwrap().ends_with("the app was told to"));
    assert!(panic["stack"].as_str().unwrap().contains("src/backend/tests.rs:"));
    assert!(panic["backend_log"].to_string().contains("the fake backend was told to"));
}

#[test]
fn outside_dev_mode_nothing_is_reported() {
    let scratch = Scratch::new("no_reports");
    let port = free_port();
    let _backend = BackendHandle::start(options(port, &scratch.fake_backend())).unwrap();
    kill(&scratch.pids()[0]);
    wait_until("a restart", || scratch.pids().len() == 2 && listening(port));
    std::thread::sleep(RESTART_DELAY);
    assert!(scratch.reports().is_empty());
}

/// why: an inherited target folder would let the scratch build replace the real `roger-backend`.
fn rerun_without_shared_target(test: &str) -> bool {
    const SHARED: [&str; 2] = ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"];
    if SHARED.iter().all(|name| std::env::var_os(name).is_none()) {
        return false;
    }
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", &format!("backend::tests::{test}"), "--nocapture"]);
    for name in SHARED {
        command.env_remove(name);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

#[test]
fn a_dev_reload_swaps_the_backend_and_counts_resumed_threads() {
    if rerun_without_shared_target("a_dev_reload_swaps_the_backend_and_counts_resumed_threads") {
        return;
    }
    let scratch = Scratch::new("reload");
    let binary = scratch.fake_backend();
    let crate_dir = scratch.0.join("crates/roger-backend");
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    std::fs::write(
        scratch.0.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/roger-backend\"]\n",
    )
    .unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"roger-backend\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        scratch.0.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"roger-backend\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(crate_dir.join("src/main.rs"), "fn main() {}\n").unwrap();

    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(scratch.0.clone()),
        ..options(port, &binary)
    })
    .unwrap();
    let mut state = AppState::demo();
    backend.reload_dev(DevBuildTarget::Backend);
    wait_until("the reload", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        assert_eq!(state.dev_backend_status.error, None);
        state.dev_backend_status.last_reloaded_at.is_some()
    });
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Backend reloaded — continuing 2 threads")
    );
    assert_eq!(scratch.pids().len(), 2);
    assert!(listening(port));
}

/// why: a plain pass unless the test below started it.
#[test]
fn restarting_app_process() {
    let Some(root) = std::env::var_os("RESTARTING_APP_ROOT").map(PathBuf::from) else {
        return;
    };
    let port = std::env::var("RESTARTING_APP_PORT").unwrap().parse().unwrap();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(root.clone()),
        ..options(port, &root.join("roger-backend"))
    })
    .unwrap();
    let runs = root.join("runs");
    let before = std::fs::read_to_string(&runs).unwrap_or_default();
    let carried = backend.carried().map_or(0, str::len);
    let run = format!("{} {} {carried}\n", std::process::id(), backend.token());
    std::fs::write(&runs, format!("{before}{run}")).unwrap();
    if before.is_empty() {
        panic!("{:?}", backend.restart_app(Some("x".repeat(1 << 20))));
    }
}

#[test]
fn restarting_the_app_keeps_its_backend_and_what_it_held() {
    let scratch = Scratch::new("app_restart");
    scratch.fake_backend();
    let port = free_port();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "backend::tests::restarting_app_process", "--nocapture"])
        .env("RESTARTING_APP_ROOT", &scratch.0)
        .env("RESTARTING_APP_PORT", port.to_string())
        .status()
        .unwrap();
    assert!(status.success());
    let runs = std::fs::read_to_string(scratch.0.join("runs")).unwrap();
    let runs: Vec<&str> = runs.lines().collect();
    assert_eq!(runs.len(), 2);
    let first = runs[0].strip_suffix(" 0").unwrap();
    assert_eq!(runs[1], format!("{first} {}", 1 << 20));
    assert_eq!(scratch.pids().len(), 1);
    assert!(!listening(port));
}

#[test]
fn backend_is_current_skips_restarting_the_backend_process() {
    if rerun_without_shared_target("backend_is_current_skips_restarting_the_backend_process") {
        return;
    }
    let scratch = Scratch::new("backend_current");
    let binary = scratch.fake_backend();
    let crate_dir = scratch.0.join("crates/roger-backend");
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    std::fs::write(
        scratch.0.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/roger-backend\"]\n",
    )
    .unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"roger-backend\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        scratch.0.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"roger-backend\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(crate_dir.join("src/main.rs"), "fn main() {}\n").unwrap();

    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(scratch.0.clone()),
        ..options(port, &binary)
    })
    .unwrap();
    let mut state = AppState::demo();
    backend.reload_dev(DevBuildTarget::Backend);
    wait_until("first backend reload", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        state.dev_backend_status.last_reloaded_at.is_some()
    });
    assert_eq!(scratch.pids().len(), 2);

    backend.reload_dev(DevBuildTarget::Backend);
    wait_until("no-op backend build to settle", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        state.dev_backend_status.state == DevBackendState::Clean
    });
    assert_eq!(scratch.pids().len(), 2);
    assert!(listening(port));
}

#[test]
fn safe_point_ready_triggers_app_restart_after_app_build() {
    let scratch = Scratch::new("safe_point");
    let binary = scratch.fake_backend();
    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(scratch.0.clone()),
        ..options(port, &binary)
    })
    .unwrap();

    backend
        .messages
        .send(Message::Built(DevBuildTarget::App, Ok(Built::App)))
        .unwrap();

    let mut saw_apply_ready = false;
    wait_until("ApplyReady event", || {
        while let Some(event) = backend.try_event() {
            if matches!(event, BackendEvent::ApplyReady) {
                saw_apply_ready = true;
            }
        }
        saw_apply_ready
    });

    backend.set_waiting_reason(Some("Typing".into()));
    let mut state = AppState::demo();
    wait_until("WaitingSafePoint reason", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        state.dev_backend_status.state == DevBackendState::WaitingSafePoint
            && state.dev_backend_status.waiting_reason.as_deref() == Some("Typing")
    });

    backend.safe_point_ready();
    let mut saw_restart = false;
    wait_until("RestartApp event", || {
        while let Some(event) = backend.try_event() {
            if matches!(event, BackendEvent::RestartApp) {
                saw_restart = true;
            }
        }
        saw_restart
    });
}

#[test]
fn restart_guard_detects_rapid_and_same_binary_loops() {
    let fresh = RestartGuard::default();
    assert!(!should_trip_restart_guard(&fresh, 1000, Some(42)));

    let first = next_restart_guard(&fresh, true, 1000, Some(42));
    assert_eq!(first.consecutive_auto_restarts, 1);
    assert!(!should_trip_restart_guard(&first, 1005, Some(99)));
    assert!(should_trip_restart_guard(&first, 1005, Some(42)));

    let second = next_restart_guard(&first, true, 1010, Some(99));
    assert_eq!(second.consecutive_auto_restarts, 2);
    assert!(should_trip_restart_guard(&second, 1020, Some(123)));
    assert!(!should_trip_restart_guard(&second, 1030, Some(123)));

    let after_cooldown = next_restart_guard(&second, true, 1030, Some(123));
    assert_eq!(after_cooldown.consecutive_auto_restarts, 1);
    assert!(!should_trip_restart_guard(&after_cooldown, 1035, Some(456)));
}

/// why: run by hand, as it starts the real backend on throwaway data.
#[test]
#[ignore = "needs a built roger-backend; run with ROGER_DATA_DIR set to an empty folder"]
fn manual_real_backend_survives_a_kill_and_a_dev_reload() {
    std::env::var_os("ROGER_DATA_DIR").expect("set ROGER_DATA_DIR to an empty folder");
    let scratch = Scratch::new("real");
    let root = repo_root(&std::env::current_exe().unwrap()).unwrap();
    let real = root.join("target/debug/roger-backend");
    let binary = scratch.script(&format!("exec '{}'", real.display()));
    let port = free_port();
    let backend = BackendHandle::start(BackendOptions {
        dev_root: Some(root),
        ..options(port, &binary)
    })
    .unwrap();
    let client = roger_state::BackendClient::new(backend.url(), Some(backend.token().to_string()));
    let bootstrap = || backend.runtime.block_on(client.fetch_bootstrap());
    bootstrap().unwrap();

    kill(&scratch.pids()[0]);
    wait_until("the restarted backend", || scratch.pids().len() == 2 && bootstrap().is_ok());

    backend.reload_dev(DevBuildTarget::Backend);
    let mut state = AppState::demo();
    wait_until("the reload", || {
        while let Some(event) = backend.try_event() {
            event.apply(&mut state);
        }
        state.dev_backend_status.last_reloaded_at.is_some()
    });
    assert_eq!(state.status_toast.as_deref(), Some("Backend reloaded"));
    assert_eq!(scratch.pids().len(), 3);
    bootstrap().unwrap();
    let _ = std::thread::spawn(|| panic!("reported to the real backend")).join();
    std::thread::sleep(RESTART_DELAY);
    drop(backend);
    assert!(!listening(port));
}
