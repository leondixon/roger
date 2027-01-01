use super::updater::{self, HubUpdater, Setup};
use crate::app::ServerState;
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
use crate::coordination::orchestrator::types::OrchTaskStatus;
use crate::coordination::orchestrator::{runner, UpdateHold};
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use crate::worker::boot_guard::{self, BootCheck, Limits};
use crate::worker::self_update::ManagedSource;
use roger_protocol::{HubUpdateAction, HubUpdateState, HubUpdateStatus};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const BUILD_INPUT: &str = "crates/roger-backend/src/lib.rs";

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

struct Hub {
    root: PathBuf,
    state: ServerState,
}

impl Hub {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("roger-hub-update-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let data = root.join("data");
        for dir in ["remote.git", "work", "data"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let db = Database::open(&data).unwrap();
        let agents = AgentRegistry::open(&data).unwrap();
        agents.register_fast_mock();
        let mut state = ServerState::new_with_data_dir(db, agents, data, 0);
        state.hub_identity.hub = true;
        state.hub_identity.name = "mini".to_string();
        crate::sync::resume(&state).unwrap();
        let hub = Self { root, state };

        git(&hub.remote(), &["init", "--bare", "--initial-branch=main"]);
        git(&hub.work(), &["init", "--initial-branch=main"]);
        git(&hub.work(), &["remote", "add", "origin", hub.remote().to_str().unwrap()]);
        write_script(&hub.exe(), "# old");
        hub.answer_with_schema(&hub.schema());
        write_script(
            &hub.root.join("fake-bin/cargo"),
            &format!(
                r##"case "$*" in *incremental=true*) echo "$(git rev-parse HEAD)" >> "{builds}";; esac
grep -q broken {BUILD_INPUT} && echo "error: does not compile" >&2 && exit 1
out="${{CARGO_TARGET_DIR:-target}}/release"
mkdir -p "$out"
rm -f "$out/roger-backend"
cat > "$out/roger-backend" <<END
#!/bin/sh
# built $(git rev-parse HEAD)
[ "\$1 \$2" = "hub rehearse" ] && test -f "\$4/clankers.db" && cat "{schema}"
exit 0
END
chmod +x "$out/roger-backend""##,
                builds = hub.root.join("builds").display(),
                schema = hub.root.join("schema.json").display(),
            ),
        );
        hub.push("crates/roger-backend/build-inputs.txt", "crates/roger-backend\n");
        hub
    }

    fn remote(&self) -> PathBuf {
        self.root.join("remote.git")
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn exe(&self) -> PathBuf {
        self.root.join("bin/roger-backend")
    }

    fn schema(&self) -> String {
        let copy = self.root.join("schema-copy");
        fs::create_dir_all(&copy).unwrap();
        drop(Database::open(&copy).unwrap());
        updater::rehearse(&copy).unwrap()
    }

    fn answer_with_schema(&self, answer: &str) {
        fs::write(self.root.join("schema.json"), format!("{answer}\n")).unwrap();
    }

    fn push(&self, file: &str, contents: &str) -> String {
        let path = self.work().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
        git(&self.work(), &["add", "."]);
        git(&self.work(), &["commit", "-m", file]);
        git(&self.work(), &["push", "origin", "HEAD:main"]);
        git(&self.work(), &["rev-parse", "HEAD"])[..12].to_string()
    }

    fn follow(&self, running: &str) {
        self.follow_from(running, None);
    }

    fn follow_from(&self, running: &str, watch: Option<boot_guard::Watch>) {
        let remote = self.remote().to_str().unwrap().to_string();
        let path = format!(
            "{}:{}",
            self.root.join("fake-bin").display(),
            std::env::var("PATH").unwrap()
        );
        let setup = Setup {
            source: ManagedSource::new(&self.state.data_dir, &remote, "main").with_tool_path(path),
            repo_url: remote,
            exe: self.exe(),
            running_commit: Some(running.to_string()),
            dirty: false,
            unsupported: None,
            check_every: Duration::from_millis(200),
            settle_every: Duration::from_millis(20),
            confirm_after: Duration::from_millis(50),
        };
        updater::spawn(self.state.clone(), setup, watch);
    }

    fn status(&self) -> HubUpdateStatus {
        self.state.hub_updater.status(&self.state)
    }

    async fn until(&self, what: &str, done: impl Fn(&HubUpdateStatus) -> bool) -> HubUpdateStatus {
        for _ in 0..1500 {
            let status = self.status();
            if done(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never {what}: {:?}", self.status());
    }

    async fn until_state(&self, state: HubUpdateState) -> HubUpdateStatus {
        self.until(&format!("{state:?}"), |status| {
            let checked = status.last_checked_at.is_some() || state != HubUpdateState::UpToDate;
            checked && status.state == state
        })
        .await
    }

    async fn until_restart(&self) {
        let restart = self.state.hub_updater.restart_requested();
        if tokio::time::timeout(Duration::from_secs(30), restart).await.is_err() {
            panic!("never restarted: {:?}", self.status());
        }
    }

    fn installed(&self) -> String {
        fs::read_to_string(self.exe()).unwrap()
    }

    fn builds(&self) -> usize {
        fs::read_to_string(self.root.join("builds"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    async fn thread(&self) -> String {
        let id = store::create_task(
            &self.state.db,
            CreateOrchTaskParams {
                title: "Working".into(),
                goal: "Continue".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        runner::spawn_task_turn(self.state.app.clone(), id.clone(), "waitcancel".into())
            .await
            .unwrap();
        id
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn the_hub_follows_main_once_its_threads_finish() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let thread = hub.thread().await;
    hub.follow(&first);
    hub.until_state(HubUpdateState::UpToDate).await;
    hub.push("README.md", "not part of the backend");
    let second = hub.push(BUILD_INPUT, "two");

    let waiting = hub.until_state(HubUpdateState::WaitingForIdle).await;
    assert_eq!(waiting.target_commit.as_deref(), Some(second.as_str()));
    assert!(waiting.waiting_since.is_some());
    assert_eq!(waiting.detail.as_deref(), Some("1 thread still working here."));
    let late = hub.thread().await;
    let held = store::get_task(&hub.state.db, &late).unwrap().unwrap();
    assert_eq!(held.status, OrchTaskStatus::Queued);
    assert_eq!(held.queue_reason.as_deref(), Some("Waiting for this hub to update"));
    assert!(hub.installed().contains("# old"));

    hub.state.orchestrator.stop_active_task(&thread).await;
    hub.until_restart().await;

    assert!(hub.installed().contains(&format!("# built {second}")));
    let previous = fs::read_to_string(boot_guard::previous_build(&hub.exe())).unwrap();
    assert!(previous.contains("# old"));
    let pending = boot_guard::pending(&hub.state.data_dir).unwrap();
    assert_eq!((pending.from_commit, pending.to_commit), (first, second));
    assert_eq!(hub.state.orchestrator.update_hold(), UpdateHold::Everything);
    assert_eq!(hub.builds(), 1);
    assert!(hub.state.data_dir.join("backups/before-update").is_dir());
    assert!(!hub.state.data_dir.join("hub-update-rehearsal").exists());
}

#[tokio::test]
async fn update_now_does_not_wait_for_threads() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let second = hub.push(BUILD_INPUT, "two");
    let thread = hub.thread().await;
    hub.follow(&first);
    hub.until_state(HubUpdateState::WaitingForIdle).await;

    hub.state.hub_updater.ask(HubUpdateAction::UpdateNow);
    hub.until_restart().await;

    assert!(hub.installed().contains(&second));
    hub.state.orchestrator.stop_active_task(&thread).await;
}

#[tokio::test]
async fn a_newer_commit_replaces_the_one_that_is_waiting() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    hub.push(BUILD_INPUT, "two");
    let thread = hub.thread().await;
    hub.follow(&first);
    hub.until_state(HubUpdateState::WaitingForIdle).await;

    let third = hub.push(BUILD_INPUT, "three");
    hub.until("waiting with the newer build", |status| {
        status.state == HubUpdateState::WaitingForIdle
            && status.target_commit.as_deref() == Some(third.as_str())
    })
    .await;
    hub.state.orchestrator.stop_active_task(&thread).await;
    hub.until_restart().await;

    assert!(hub.installed().contains(&third));
}

#[tokio::test]
async fn changed_sync_tables_wait_for_an_ok() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let second = hub.push(BUILD_INPUT, "two");
    hub.answer_with_schema(r#"{"schema":"9-new"}"#);
    hub.follow(&first);

    hub.until_state(HubUpdateState::NeedsApproval).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(hub.status().state, HubUpdateState::NeedsApproval);
    assert_eq!(hub.state.orchestrator.update_hold(), UpdateHold::None);
    assert!(hub.installed().contains("# old"));
    assert_eq!(hub.builds(), 1);

    hub.state.hub_updater.ask(HubUpdateAction::UpdateNow);
    hub.until_restart().await;
    assert!(hub.installed().contains(&second));
}

#[tokio::test]
async fn a_failed_build_waits_for_a_newer_commit_or_a_retry() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let broken = hub.push(BUILD_INPUT, "broken");
    hub.follow(&first);

    let failed = hub.until_state(HubUpdateState::Failed).await;
    assert_eq!(failed.failed_commit.as_deref(), Some(broken.as_str()));
    assert!(failed.error.unwrap().contains("does not compile"));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(hub.builds(), 1);
    assert_eq!(hub.state.orchestrator.update_hold(), UpdateHold::None);

    hub.state.hub_updater.ask(HubUpdateAction::Retry);
    for _ in 0..500 {
        if hub.builds() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(hub.builds(), 2);
    hub.until_state(HubUpdateState::Failed).await;

    let fixed = hub.push(BUILD_INPUT, "fixed");
    hub.until_restart().await;
    assert!(hub.installed().contains(&fixed));
}

#[tokio::test]
async fn a_build_that_cannot_open_the_data_is_not_installed() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    hub.push(BUILD_INPUT, "two");
    hub.answer_with_schema("thread panicked");
    hub.follow(&first);

    let failed = hub.until_state(HubUpdateState::Failed).await;

    assert!(failed.error.unwrap().contains("could not open a copy of the hub's data"));
    assert!(hub.installed().contains("# old"));
}

#[tokio::test]
async fn following_can_be_switched_off_and_custom_builds_are_left_alone() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let second = hub.push(BUILD_INPUT, "two");
    hub.state.hub_updater.set_follow_main(&hub.state, false).unwrap();
    assert!(!HubUpdater::new(&hub.state.data_dir).status(&hub.state).follow_main);
    hub.follow(&first);
    let behind = hub
        .until("behind main", |status| {
            status.state == HubUpdateState::UpToDate && status.target_commit.is_some()
        })
        .await;
    assert_eq!(behind.target_commit.as_deref(), Some(second.as_str()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(hub.builds(), 0);
    hub.state.hub_updater.ask(HubUpdateAction::UpdateNow);
    hub.until_restart().await;
    assert!(hub.installed().contains(&second));

    let custom = Hub::new().await;
    custom.push(BUILD_INPUT, "one");
    custom.follow("abcdef012345");
    custom.until_state(HubUpdateState::CustomBuild).await;
    assert_eq!(custom.builds(), 0);
}

#[tokio::test]
async fn an_unreachable_origin_is_reported_and_recovers() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let away = hub.root.join("away.git");
    fs::rename(hub.remote(), &away).unwrap();
    hub.follow(&first);
    let offline = hub.until_state(HubUpdateState::Offline).await;
    assert!(offline.detail.is_some());

    fs::rename(&away, hub.remote()).unwrap();
    hub.until_state(HubUpdateState::UpToDate).await;
}

#[tokio::test]
async fn an_update_that_was_undone_is_reported_and_not_tried_again() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let second = hub.push(BUILD_INPUT, "two");
    let data = hub.state.data_dir.clone();
    fs::copy(hub.exe(), boot_guard::previous_build(&hub.exe())).unwrap();
    write_script(&hub.exe(), "# crashes");
    boot_guard::arm(&data, &hub.exe(), &first, &second).unwrap();
    let limits = Limits::default();
    let mut boot = BootCheck::Clean;
    for _ in 0..4 {
        boot = boot_guard::check_on_boot(&data, &hub.exe(), &limits);
    }
    assert!(matches!(boot, BootCheck::RolledBack(_)));
    assert!(hub.installed().contains("# old"));

    hub.follow(&first);
    let status = hub.until_state(HubUpdateState::RolledBack).await;
    assert_eq!(status.rolled_back_from.as_deref(), Some(second.as_str()));
    assert!(status.error.unwrap().contains("failed to start 3 times"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(hub.builds(), 0);

    let third = hub.push(BUILD_INPUT, "three");
    hub.until_restart().await;
    assert!(hub.installed().contains(&third));
}

#[tokio::test]
async fn a_new_build_is_confirmed_and_one_that_names_another_commit_is_not_built_again() {
    let hub = Hub::new().await;
    let first = hub.push(BUILD_INPUT, "one");
    let second = hub.push(BUILD_INPUT, "two");
    let data = hub.state.data_dir.clone();
    let armed = || {
        boot_guard::arm(&data, &hub.exe(), &first, &second).unwrap();
        match boot_guard::check_on_boot(&data, &hub.exe(), &Limits::default()) {
            BootCheck::Pending(update) => boot_guard::watch(&data, update, Limits::default()),
            other => panic!("{other:?}"),
        }
    };
    hub.follow_from(&second, Some(armed()));
    hub.until_state(HubUpdateState::UpToDate).await;
    assert!(boot_guard::pending(&data).is_none());

    let other = Hub::new().await;
    let first = other.push(BUILD_INPUT, "one");
    let second = other.push(BUILD_INPUT, "two");
    let data = other.state.data_dir.clone();
    boot_guard::arm(&data, &other.exe(), &first, &second).unwrap();
    let BootCheck::Pending(update) =
        boot_guard::check_on_boot(&data, &other.exe(), &Limits::default())
    else {
        panic!("not pending");
    };
    let watch = boot_guard::watch(&data, update, Limits::default());
    other.follow_from(&first, Some(watch));
    let failed = other.until_state(HubUpdateState::Failed).await;
    assert!(failed.error.unwrap().contains(&second));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(other.builds(), 0);
}
