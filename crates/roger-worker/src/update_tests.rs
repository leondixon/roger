use crate::boot_guard::{self, BootCheck, Limits};
use crate::git_build::Toolchain;
use crate::self_update::{
    self, GitUpdateOutcome, ManagedSource, RebuildRequest, UpdateTarget,
};
use crate::server::{build_worker_router, no_extra_routes, WorkerServerConfig, WorkerServerState};
use std::fs;
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

struct Sandbox {
    root: PathBuf,
    remote: PathBuf,
    work: PathBuf,
    data: PathBuf,
    tool_path: String,
}

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("roger-update-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let (remote, work, data) = (root.join("remote.git"), root.join("work"), root.join("data"));
        fs::create_dir_all(&remote).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&data).unwrap();
        git(&remote, &["init", "--bare", "--initial-branch=main"]);
        git(&work, &["init", "--initial-branch=main"]);
        git(&work, &["remote", "add", "origin", remote.to_str().unwrap()]);
        let fake_bin = root.join("fake-bin");
        write_script(
            &fake_bin.join("cargo"),
            r##"out="${CARGO_TARGET_DIR:-target}/release"
mkdir -p "$out"
rm -f "$out/roger-backend"
printf '#!/bin/sh\n# built %s\nexit 0\n' "$(git rev-parse HEAD)" > "$out/roger-backend"
chmod +x "$out/roger-backend""##,
        );
        let tool_path = format!(
            "{}:{}",
            fake_bin.display(),
            std::env::var("PATH").unwrap()
        );
        let sandbox = Self {
            root,
            remote,
            work,
            data,
            tool_path,
        };
        sandbox.push("crates/roger-backend/build-inputs.txt", "crates/roger-backend\n");
        sandbox.push("crates/roger-backend/Cargo.toml", "[package]\n");
        sandbox.push(".gitignore", "target\n");
        sandbox
    }

    fn push(&self, file: &str, contents: &str) -> String {
        let path = self.work.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
        git(&self.work, &["add", "."]);
        git(&self.work, &["commit", "-m", file]);
        git(&self.work, &["push", "origin", "HEAD:main"]);
        git(&self.work, &["rev-parse", "HEAD"])
    }

    fn checkout(&self) -> PathBuf {
        let dir = self.root.join("checkout");
        git(
            &self.root,
            &["clone", self.remote.to_str().unwrap(), dir.to_str().unwrap()],
        );
        dir
    }

    fn tools(&self) -> Toolchain {
        Toolchain::with_path(self.tool_path.clone())
    }

    fn source(&self) -> ManagedSource {
        ManagedSource::new(&self.data, self.remote.to_str().unwrap(), "main")
            .with_tool_path(self.tool_path.clone())
    }

    fn installed(&self) -> PathBuf {
        let exe = self.root.join("bin").join("roger-backend");
        write_script(&exe, "echo old");
        exe
    }

    async fn rebuild(
        &self,
        exe: &Path,
        checkout: &Path,
        target: Option<&str>,
    ) -> Result<GitUpdateOutcome, String> {
        self_update::rebuild_with(
            &self.tools(),
            RebuildRequest {
                exe,
                data_dir: &self.data,
                configured_source_dir: Some(checkout),
                branch: None,
                repo_url: None,
                target_commit: target,
                running_commit: Some("0000000"),
                running_dirty: Some(false),
            },
        )
        .await
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn contents(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[tokio::test]
async fn worker_builds_the_pinned_commit_after_main_moved_on() {
    let sandbox = Sandbox::new();
    let pinned = sandbox.push("crates/roger-backend/a.rs", "a");
    let checkout = sandbox.checkout();
    sandbox.push("crates/roger-backend/b.rs", "b");
    let exe = sandbox.installed();
    let old = contents(&exe);

    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    let (state, proxy) = WorkerServerState::new(WorkerServerConfig {
        node_id: "wkr_pin".to_string(),
        worker_name: "Pin Worker".to_string(),
        bind_ip: IpAddr::from([127, 0, 0, 1]),
        port: 0,
        data_dir: sandbox.data.clone(),
        token: "rgw_pin".to_string(),
        max_concurrent_tasks: 2,
        max_heavy_commands: 2,
        register_mock_agent: false,
        update_target: Some(UpdateTarget {
            exe: exe.clone(),
            restart: Arc::new(move || flag.store(true, Ordering::SeqCst)),
        }),
        source_dir: Some(checkout.clone()),
        allow_terminals: false,
        config_path: None,
        projects_root: None,
    })
    .await
    .unwrap();
    *state.toolchain_override.lock().unwrap() = Some(sandbox.tools());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_worker_router(state, no_extra_routes);
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
        proxy.abort();
    });

    let response = reqwest::Client::new()
        .post(format!("http://{addr}/worker/update/from-git"))
        .bearer_auth("rgw_pin")
        .json(&serde_json::json!({ "target_commit": &pinned[..12] }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap();

    assert!(status.is_success(), "{body}");
    assert_eq!(body["commit"], &pinned[..12]);
    assert!(contents(&exe).contains(&pinned));
    assert_eq!(contents(&boot_guard::previous_build(&exe)), old);
    let pending = boot_guard::pending(&sandbox.data).unwrap();
    assert_eq!(pending.to_commit, pinned[..12]);
    assert_eq!(pending.exe, exe);
    for _ in 0..100 {
        if restarted.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(restarted.load(Ordering::SeqCst));
    server.abort();
}

#[tokio::test]
async fn commits_outside_origin_main_are_refused() {
    let sandbox = Sandbox::new();
    let checkout = sandbox.checkout();
    fs::write(checkout.join("local.txt"), "never pushed").unwrap();
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-m", "local only"]);
    let foreign = git(&checkout, &["rev-parse", "HEAD"]);
    let exe = sandbox.installed();
    let old = contents(&exe);

    for (commit, expected) in [
        (foreign.as_str(), "is not part of origin/main"),
        ("0123456789ab", "is not in the Roger repository"),
        ("--upload-pack=x", "is not a commit id"),
        ("abc", "is not a commit id"),
    ] {
        let error = sandbox
            .rebuild(&exe, &checkout, Some(commit))
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{commit}: {error}");
    }
    let source = sandbox.source();
    source.target_commit().await.unwrap();
    assert!(source.build(&foreign).await.is_err());
    assert_eq!(contents(&exe), old);
    assert!(boot_guard::pending(&sandbox.data).is_none());
}

#[tokio::test]
async fn managed_source_follows_build_inputs_and_survives_an_unreachable_origin() {
    let sandbox = Sandbox::new();
    let code = sandbox.push("crates/roger-backend/a.rs", "a");
    let source = sandbox.source();
    let first = source.target_commit().await.unwrap();
    assert_eq!(first.commit, code[..12]);
    assert_eq!(first.head, code);
    assert_eq!(
        self_update::remote_head(sandbox.remote.to_str().unwrap(), "main")
            .await
            .unwrap(),
        code
    );

    let docs = sandbox.push("docs/readme.md", "words");
    let after_docs = source.target_commit().await.unwrap();
    assert_eq!(after_docs.commit, first.commit);
    assert_eq!(after_docs.head, docs);

    let away = sandbox.root.join("away.git");
    fs::rename(&sandbox.remote, &away).unwrap();
    assert!(source.target_commit().await.is_err());
    assert!(self_update::remote_head(sandbox.remote.to_str().unwrap(), "main")
        .await
        .is_err());
    let built = source.build(&first.commit).await.unwrap();
    assert!(contents(&built).contains(&code));
    assert!(built.starts_with(sandbox.data.join("roger-src")));
    self_update::trial(&built).await.unwrap();

    fs::rename(&away, &sandbox.remote).unwrap();
    let newer = sandbox.push("crates/roger-backend/b.rs", "b");
    let next = source.target_commit().await.unwrap();
    assert_eq!(next.commit, newer[..12]);
    assert!(contents(&source.build(&next.commit).await.unwrap()).contains(&newer));
}

#[tokio::test]
async fn an_unreachable_first_clone_leaves_nothing_behind() {
    let sandbox = Sandbox::new();
    let away = sandbox.root.join("away.git");
    fs::rename(&sandbox.remote, &away).unwrap();
    let source = sandbox.source();
    assert!(source.target_commit().await.is_err());
    assert!(!sandbox.data.join("roger-src").exists());

    fs::rename(&away, &sandbox.remote).unwrap();
    source.target_commit().await.unwrap();
}

#[tokio::test]
async fn building_over_the_running_program_still_keeps_the_old_build() {
    let sandbox = Sandbox::new();
    let commit = sandbox.push("crates/roger-backend/a.rs", "a");
    let checkout = sandbox.checkout();
    let exe = checkout.join("target/release/roger-backend");
    write_script(&exe, "echo old");
    let old = contents(&exe);

    sandbox
        .rebuild(&exe, &checkout, Some(&commit))
        .await
        .unwrap();

    assert!(contents(&exe).contains(&commit));
    assert_eq!(contents(&boot_guard::previous_build(&exe)), old);
}

#[tokio::test]
async fn updates_build_the_lean_hub_incrementally_and_retry_cold_when_the_cache_is_bad() {
    let sandbox = Sandbox::new();
    let commit = sandbox.push("crates/roger-backend/a.rs", "a");
    let log = sandbox.root.join("cargo-args.log");
    write_script(
        &sandbox.root.join("fake-bin").join("cargo"),
        &format!(
            r##"echo "$*" >> '{}'
case "$*" in *incremental=true*) [ -e '{}' ] && exit 1;; esac
out="${{CARGO_TARGET_DIR:-target}}/release"
mkdir -p "$out"
printf '#!/bin/sh\nexit 0\n' > "$out/roger-backend"
chmod +x "$out/roger-backend""##,
            log.display(),
            sandbox.root.join("corrupt-cache").display(),
        ),
    );
    let source = sandbox.source();

    source.build(&commit).await.unwrap();
    let logged = contents(&log);
    let invocations: Vec<&str> = logged.lines().collect();
    assert_eq!(invocations.len(), 1);
    assert!(invocations[0].ends_with(
        "build --release --config profile.release.codegen-units=16 \
         --config profile.release.lto=\"off\" --config profile.release.incremental=true \
         -p roger-backend --bin roger-backend --no-default-features --features hub"
    ));

    fs::write(sandbox.root.join("corrupt-cache"), "").unwrap();
    source.build(&commit).await.unwrap();
    let logged = contents(&log);
    let retried: Vec<&str> = logged.lines().skip(1).collect();
    assert_eq!(retried.len(), 2);
    assert!(retried[0].contains("profile.release.incremental=true"));
    assert!(retried[1].contains("profile.release.incremental=false"));
}

struct Swapped {
    sandbox: Sandbox,
    exe: PathBuf,
    old: String,
    exits: mpsc::Receiver<i32>,
    limits: Limits,
}

fn swapped(confirm_within: Duration) -> Swapped {
    let sandbox = Sandbox::new();
    let exe = sandbox.installed();
    let old = contents(&exe);
    let next = sandbox.root.join("next");
    write_script(&next, "exit 1");
    boot_guard::arm(&sandbox.data, &exe, "old-commit", "new-commit").unwrap();
    self_update::swap_in(&exe, &next).unwrap();
    let (sent, exits) = mpsc::channel();
    let limits = Limits {
        confirm_within,
        exit: Arc::new(move |code| sent.send(code).unwrap()),
        ..Limits::default()
    };
    Swapped {
        sandbox,
        exe,
        old,
        exits,
        limits,
    }
}

#[test]
fn a_build_that_fails_to_start_three_times_is_rolled_back() {
    let update = swapped(Duration::from_secs(60));
    let data = &update.sandbox.data;
    for boot in 1..=3 {
        let check = boot_guard::check_on_boot(data, &update.exe, &update.limits);
        assert!(
            matches!(&check, BootCheck::Pending(pending) if pending.boots == boot),
            "{check:?}"
        );
    }

    let check = boot_guard::check_on_boot(data, &update.exe, &update.limits);

    assert!(matches!(check, BootCheck::RolledBack(_)), "{check:?}");
    assert_eq!(contents(&update.exe), update.old);
    let rolled_back = boot_guard::take_rollback(data).unwrap();
    assert_eq!(rolled_back.from_commit, "old-commit");
    assert_eq!(rolled_back.to_commit, "new-commit");
    assert!(boot_guard::take_rollback(data).is_none());
    assert_eq!(
        boot_guard::check_on_boot(data, &update.exe, &update.limits),
        BootCheck::Clean
    );
}

#[test]
fn a_build_that_hangs_is_rolled_back() {
    let update = swapped(Duration::from_millis(100));
    let data = &update.sandbox.data;
    let BootCheck::Pending(pending) =
        boot_guard::check_on_boot(data, &update.exe, &update.limits)
    else {
        panic!("expected a pending update");
    };
    let _watch = boot_guard::watch(data, pending, update.limits.clone());

    assert_eq!(update.exits.recv_timeout(Duration::from_secs(10)), Ok(75));
    assert_eq!(contents(&update.exe), update.old);
    assert!(boot_guard::pending(data).is_none());
    assert!(boot_guard::take_rollback(data).is_some());
}

#[test]
fn a_confirmed_build_stays() {
    let update = swapped(Duration::from_millis(100));
    let data = &update.sandbox.data;
    let new = contents(&update.exe);
    let BootCheck::Pending(pending) =
        boot_guard::check_on_boot(data, &update.exe, &update.limits)
    else {
        panic!("expected a pending update");
    };
    boot_guard::watch(data, pending, update.limits.clone()).confirm();

    assert!(update
        .exits
        .recv_timeout(Duration::from_millis(400))
        .is_err());
    assert_eq!(contents(&update.exe), new);
    assert!(boot_guard::pending(data).is_none());
    assert!(boot_guard::take_rollback(data).is_none());
}

#[test]
fn confirming_an_older_build_leaves_a_newer_update_guarded() {
    let update = swapped(Duration::from_secs(60));
    let data = &update.sandbox.data;
    let BootCheck::Pending(pending) =
        boot_guard::check_on_boot(data, &update.exe, &update.limits)
    else {
        panic!("expected a pending update");
    };
    let watch = boot_guard::watch(data, pending, update.limits.clone());
    boot_guard::arm(data, &update.exe, "new-commit", "newest-commit").unwrap();

    watch.confirm();

    assert_eq!(
        boot_guard::pending(data).unwrap().to_commit,
        "newest-commit"
    );
}

#[test]
fn a_missing_previous_build_is_recorded_without_looping() {
    let update = swapped(Duration::from_secs(60));
    let data = &update.sandbox.data;
    let new = contents(&update.exe);
    fs::remove_file(boot_guard::previous_build(&update.exe)).unwrap();
    for _ in 1..=3 {
        boot_guard::check_on_boot(data, &update.exe, &update.limits);
    }

    let check = boot_guard::check_on_boot(data, &update.exe, &update.limits);

    assert!(matches!(check, BootCheck::NotRestored(_)), "{check:?}");
    assert_eq!(contents(&update.exe), new);
    assert_eq!(
        boot_guard::check_on_boot(data, &update.exe, &update.limits),
        BootCheck::Clean
    );
    assert!(boot_guard::take_rollback(data).is_some());
}

#[tokio::test]
async fn a_swap_that_fails_is_disarmed() {
    let sandbox = Sandbox::new();
    let exe = sandbox.root.join("in-the-way");
    fs::create_dir_all(&exe).unwrap();
    let build = b"#!/bin/sh\nexit 0\n";

    let result = self_update::install_guarded(
        &exe,
        build,
        &self_update::fingerprint(build),
        Some(self_update::Replacing {
            data_dir: &sandbox.data,
            from_commit: Some("old-commit"),
            to_commit: None,
        }),
    )
    .await;

    assert!(result.is_err());
    assert!(boot_guard::pending(&sandbox.data).is_none());
}
