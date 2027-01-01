use super::backup::{backups_dir, create_backup, prune_old_backups};
use super::cli::HUB_LAUNCHD_LABEL;
use super::{load_or_create_machine_id, machine_id_path};
use crate::app::ServerState;
use crate::coordination::orchestrator::bus::OrchestratorCoordinator;
use crate::coordination::orchestrator::UpdateHold;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::mcp::secrets::write_private;
use crate::sync::catalog::CATALOG;
use crate::worker::boot_guard;
use crate::worker::self_update::{
    self, build_git_dirty, commits_match, missing_build_tools, ManagedSource, UpdateTarget,
    DEFAULT_ROGER_REPO_URL,
};
use chrono::{SecondsFormat, Utc};
use roger_protocol::{HubUpdateAction, HubUpdateState, HubUpdateStatus};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

const RECORD_FILE: &str = "hub-update.json";
const BRANCH: &str = "main";
const KEPT_BACKUPS: usize = 3;
const REHEARSAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const RESTART_GRACE: Duration = Duration::from_secs(15);
const RESTART_EXIT: i32 = 75;
const LONG_WAIT: Duration = Duration::from_secs(60 * 60);
/// why: opening a big database and settling interrupted merges can take minutes on a small hub.
pub const CONFIRM_WITHIN: Duration = Duration::from_secs(10 * 60);
pub const REHEARSE_COMMAND: &str = "rehearse";

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    follow_main: bool,
    failed_commit: Option<String>,
    rolled_back_from: Option<String>,
    error: Option<String>,
    approved_schema: Option<String>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            follow_main: true,
            failed_commit: None,
            rolled_back_from: None,
            error: None,
            approved_schema: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Rehearsal {
    schema: String,
}

fn schema_of(db: &Database) -> Result<String, String> {
    db.with_conn(|conn| CATALOG.fingerprint(conn).map_err(|e| e.to_string()))
}

pub fn rehearse(data_dir: &Path) -> Result<String, String> {
    if !data_dir.join("clankers.db").is_file() {
        return Err(format!("{} has no database to try", data_dir.display()));
    }
    let db = Database::open(data_dir)?;
    // why: a starting hub also changes the synced tables here, so stopping at `open` would miss that.
    crate::sync::install(&db, &load_or_create_machine_id(data_dir)?)?;
    let schema = schema_of(&db)?;
    serde_json::to_string(&Rehearsal { schema }).map_err(|e| e.to_string())
}

pub struct Setup {
    pub repo_url: String,
    pub source: ManagedSource,
    pub exe: PathBuf,
    pub running_commit: Option<String>,
    pub dirty: bool,
    pub unsupported: Option<String>,
    pub check_every: Duration,
    pub settle_every: Duration,
    pub confirm_after: Duration,
}

impl Setup {
    pub fn this_hub(data_dir: &Path) -> Self {
        let target = UpdateTarget::this_program();
        let missing = missing_build_tools();
        let unsupported = if crate::sandbox_mode::enabled() {
            Some("A sandbox does not update itself.".to_string())
        } else if let Err(e) = &target {
            Some(e.clone())
        } else if !self_update::supervised_by(HUB_LAUNCHD_LABEL) {
            Some(
                "This hub was started by hand, so nothing would start it again. Run `roger-backend hub install`."
                    .to_string(),
            )
        } else if !missing.is_empty() {
            Some(format!(
                "This hub needs {} to build Roger. Install it, then restart the hub.",
                missing.join(" and ")
            ))
        } else {
            None
        };
        Self {
            repo_url: DEFAULT_ROGER_REPO_URL.to_string(),
            source: ManagedSource::new(data_dir, DEFAULT_ROGER_REPO_URL, BRANCH),
            exe: target.map(|target| target.exe).unwrap_or_default(),
            running_commit: super::build_commit(),
            dirty: build_git_dirty() == Some(true),
            unsupported,
            check_every: Duration::from_secs(60),
            settle_every: Duration::from_secs(1),
            confirm_after: Duration::from_secs(60),
        }
    }
}

pub struct HubUpdater {
    record_path: PathBuf,
    record: Mutex<Record>,
    status: Mutex<HubUpdateStatus>,
    asked: Mutex<Option<HubUpdateAction>>,
    wake: Notify,
    restart: watch::Sender<bool>,
}

impl HubUpdater {
    pub fn new(data_dir: &Path) -> Self {
        let record_path = data_dir.join(RECORD_FILE);
        let record = match fs::read(&record_path) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|e| {
                eprintln!("[hub-update] ignoring unreadable {}: {e}", record_path.display());
                Record::default()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[hub-update] cannot read {}: {e}", record_path.display());
                }
                Record::default()
            }
        };
        Self {
            record_path,
            record: Mutex::new(record),
            status: Mutex::default(),
            asked: Mutex::default(),
            wake: Notify::new(),
            restart: watch::channel(false).0,
        }
    }

    pub fn status(&self, state: &ServerState) -> HubUpdateStatus {
        let record = lock(&self.record).clone();
        HubUpdateStatus {
            hub_name: state.hub_identity.name.clone(),
            follow_main: record.follow_main,
            error: record.error,
            failed_commit: record.failed_commit,
            rolled_back_from: record.rolled_back_from,
            ..lock(&self.status).clone()
        }
    }

    pub fn ask(&self, action: HubUpdateAction) {
        let mut asked = lock(&self.asked);
        if action != HubUpdateAction::Check || asked.is_none() {
            *asked = Some(action);
        }
        drop(asked);
        self.wake.notify_one();
    }

    pub fn set_follow_main(&self, state: &ServerState, follow_main: bool) -> Result<(), String> {
        self.edit_record(state, |record| record.follow_main = follow_main)?;
        self.wake.notify_one();
        Ok(())
    }

    pub async fn restart_requested(&self) {
        let mut restart = self.restart.subscribe();
        if restart.wait_for(|restart| *restart).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    pub fn exit_if_restarting(&self) {
        if *self.restart.borrow() {
            std::process::exit(RESTART_EXIT);
        }
    }

    fn follows_main(&self) -> bool {
        lock(&self.record).follow_main
    }

    fn edit_record(
        &self,
        state: &ServerState,
        edit: impl FnOnce(&mut Record),
    ) -> Result<(), String> {
        {
            let mut record = lock(&self.record);
            let mut next = record.clone();
            edit(&mut next);
            if next == *record {
                return Ok(());
            }
            let json = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
            write_private(&self.record_path, &json)?;
            *record = next;
        }
        self.publish(state);
        Ok(())
    }

    fn show(&self, state: &ServerState, edit: impl FnOnce(&mut HubUpdateStatus)) {
        {
            let mut status = lock(&self.status);
            let before = status.clone();
            edit(&mut status);
            if *status == before {
                return;
            }
        }
        self.publish(state);
    }

    fn show_state(&self, state: &ServerState, next: HubUpdateState, detail: Option<String>) {
        self.show(state, |status| {
            status.state = next;
            status.detail = detail;
            if next != HubUpdateState::WaitingForIdle {
                status.waiting_since = None;
            }
        });
    }

    fn publish(&self, state: &ServerState) {
        state
            .events
            .publish(ServerEvent::HubUpdateChanged(self.status(state)));
    }
}

struct Hold {
    orchestrator: OrchestratorCoordinator,
    until_exit: bool,
}

impl Hold {
    fn set(&self, hold: UpdateHold) {
        self.orchestrator.set_update_hold(hold);
    }

    /// why: nothing may start between the swap and the exit.
    fn keep_until_exit(mut self) {
        self.until_exit = true;
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if !self.until_exit {
            self.orchestrator.set_update_hold(UpdateHold::None);
        }
    }
}

struct Ready {
    commit: String,
    binary: PathBuf,
    schema: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Wait,
    Again,
    Restart,
}

enum Settled {
    Yes(Box<Hold>),
    MainMoved,
    CalledOff,
}

struct Run {
    state: ServerState,
    setup: Setup,
    ready: Option<Ready>,
    known: Option<self_update::TargetCommit>,
    wanted: bool,
}

pub fn spawn(
    state: ServerState,
    setup: Setup,
    update_watch: Option<boot_guard::Watch>,
) -> tokio::task::JoinHandle<()> {
    // why: until the new build is trusted, workers must not follow it.
    state.workers.set_worker_updates_held(update_watch.is_some());
    tokio::spawn(async move {
        let mut run = Run {
            state,
            setup,
            ready: None,
            known: None,
            wanted: false,
        };
        run.start(update_watch).await;
        loop {
            match run.step().await {
                Next::Restart => return,
                Next::Again => {}
                Next::Wait => {
                    let updater = run.state.hub_updater.clone();
                    tokio::select! {
                        () = updater.wake.notified() => {}
                        () = tokio::time::sleep(run.setup.check_every) => {}
                    }
                }
            }
        }
    })
}

impl Run {
    fn updater(&self) -> &HubUpdater {
        &self.state.hub_updater
    }

    fn show(&self, next: HubUpdateState, detail: Option<String>) {
        self.updater().show_state(&self.state, next, detail);
    }

    fn save(&self, edit: impl FnOnce(&mut Record)) {
        if let Err(e) = self.updater().edit_record(&self.state, edit) {
            eprintln!("[hub-update] {e}");
        }
    }

    fn fail(&mut self, commit: &str, error: String) -> Next {
        eprintln!("[hub-update] the update to {commit} failed: {error}");
        self.ready = None;
        self.wanted = false;
        self.save(|record| {
            record.failed_commit = Some(commit.to_string());
            record.rolled_back_from = None;
            record.error = Some(error);
        });
        self.show(HubUpdateState::Failed, None);
        Next::Wait
    }

    async fn start(&mut self, update_watch: Option<boot_guard::Watch>) {
        let running = self.setup.running_commit.clone();
        self.updater().show(&self.state, |status| status.running_commit = running.clone());

        if let Some(rolled_back) = boot_guard::take_rollback(&self.state.data_dir) {
            self.save(|record| {
                record.failed_commit = Some(rolled_back.to_commit.clone());
                record.rolled_back_from = Some(rolled_back.to_commit);
                record.error = Some(rolled_back.reason);
            });
        }
        let Some(watch) = update_watch else {
            return;
        };
        let wanted = boot_guard::pending(&self.state.data_dir).map(|update| update.to_commit);
        self.show(
            HubUpdateState::Restarting,
            Some("Checking that the new build works.".to_string()),
        );
        tokio::time::sleep(self.setup.confirm_after).await;
        while self.state.orchestrator.in_startup_recovery() {
            tokio::time::sleep(self.setup.settle_every).await;
        }
        watch.confirm();
        self.state.workers.set_worker_updates_held(false);

        // why: a build that names another commit would be built and installed again forever.
        if let Some(wanted) = wanted.filter(|w| !commits_match(Some(w), running.as_deref())) {
            let says = running.as_deref().unwrap_or("no commit");
            let error = format!("The new build says it is {says}, not {wanted}.");
            self.fail(&wanted, error);
        }
    }

    async fn step(&mut self) -> Next {
        let asked = lock(&self.updater().asked).take();
        if let Some(why) = self.setup.unsupported.clone() {
            self.show(HubUpdateState::Unsupported, Some(why));
            return Next::Wait;
        }
        if asked == Some(HubUpdateAction::UpdateNow) {
            self.approve_ready_build();
        }
        if matches!(asked, Some(HubUpdateAction::UpdateNow | HubUpdateAction::Retry)) {
            self.wanted = true;
            self.save(|record| {
                record.failed_commit = None;
                record.rolled_back_from = None;
                record.error = None;
            });
        }

        let target = match self.find_target().await {
            Ok(target) => target,
            Err(e) => {
                eprintln!("[hub-update] cannot check for updates: {e}");
                self.show(HubUpdateState::Offline, Some(e));
                return Next::Wait;
            }
        };
        self.updater().show(&self.state, |status| {
            status.last_checked_at = Some(now());
            status.target_commit = Some(target.clone());
        });

        let running = self.setup.running_commit.clone();
        if commits_match(Some(&target), running.as_deref()) && !self.setup.dirty {
            self.ready = None;
            self.wanted = false;
            self.save(|record| {
                *record = Record {
                    follow_main: record.follow_main,
                    ..Record::default()
                }
            });
            self.show(HubUpdateState::UpToDate, None);
            return Next::Wait;
        }
        if !self.wanted {
            if let Some(why) = self.custom_build().await {
                self.show(HubUpdateState::CustomBuild, Some(why));
                return Next::Wait;
            }
            let record = lock(&self.updater().record).clone();
            if commits_match(record.failed_commit.as_deref(), Some(&target)) {
                let state = match record.rolled_back_from {
                    Some(_) => HubUpdateState::RolledBack,
                    None => HubUpdateState::Failed,
                };
                self.show(state, None);
                return Next::Wait;
            }
            if !record.follow_main {
                self.show(HubUpdateState::UpToDate, None);
                return Next::Wait;
            }
        }
        self.update_to(target).await
    }

    fn approve_ready_build(&self) {
        if lock(&self.updater().status).state != HubUpdateState::NeedsApproval {
            return;
        }
        if let Some(schema) = self.ready.as_ref().and_then(|ready| ready.schema.clone()) {
            self.save(|record| record.approved_schema = Some(schema));
        }
    }

    async fn custom_build(&self) -> Option<String> {
        let Some(running) = self.setup.running_commit.as_deref() else {
            return Some("This build does not say which commit it came from.".to_string());
        };
        if self.setup.dirty {
            return Some("This build has changes that were never committed.".to_string());
        }
        (!self.setup.source.has_commit(running).await)
            .then(|| "This build has commits that are not on main.".to_string())
    }

    async fn find_target(&mut self) -> Result<String, String> {
        let head = self_update::remote_head(&self.setup.repo_url, BRANCH).await?;
        if let Some(known) = self.known.as_ref().filter(|known| known.head == head) {
            return Ok(known.commit.clone());
        }
        let target = self.setup.source.target_commit().await?;
        let commit = target.commit.clone();
        self.known = Some(target);
        Ok(commit)
    }

    async fn update_to(&mut self, target: String) -> Next {
        if self.ready.as_ref().is_none_or(|ready| ready.commit != target) {
            self.show(HubUpdateState::Building, None);
            let built = match self.setup.source.build(&target).await {
                Ok(binary) => binary,
                Err(e) => return self.fail(&target, e),
            };
            if let Err(e) = self_update::trial(&built).await {
                return self.fail(&target, e);
            }
            self.ready = Some(Ready {
                commit: target.clone(),
                binary: built,
                schema: None,
            });
        }
        let Some(ready) = self.ready.as_mut() else {
            return Next::Again;
        };
        let binary = ready.binary.clone();

        let schema = match ready.schema.clone() {
            Some(schema) => schema,
            None => {
                self.show(HubUpdateState::Rehearsing, None);
                match self.rehearse_with(&binary).await {
                    Ok(schema) => {
                        if let Some(ready) = self.ready.as_mut() {
                            ready.schema = Some(schema.clone());
                        }
                        schema
                    }
                    Err(e) => return self.fail(&target, e),
                }
            }
        };
        let current = match schema_of(&self.state.db) {
            Ok(schema) => schema,
            Err(e) => return self.fail(&target, e),
        };
        let approved = lock(&self.updater().record).approved_schema.clone();
        if schema != current && approved.as_deref() != Some(schema.as_str()) {
            self.show(HubUpdateState::NeedsApproval, None);
            return Next::Wait;
        }

        match self.settle(&target).await {
            Settled::MainMoved | Settled::CalledOff => Next::Again,
            Settled::Yes(hold) => match self.install(&target, &binary).await {
                Ok(()) => {
                    hold.keep_until_exit();
                    Next::Restart
                }
                Err(e) => {
                    drop(hold);
                    self.fail(&target, e)
                }
            },
        }
    }

    async fn back_up(&self) -> Result<PathBuf, String> {
        let data_dir = self.state.data_dir.clone();
        tokio::task::spawn_blocking(move || {
            let dir = backups_dir(&data_dir).join("before-update");
            let made = create_backup(&data_dir.join("clankers.db"), &dir, Utc::now())?;
            prune_old_backups(&dir, KEPT_BACKUPS)?;
            Ok(made)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn rehearse_with(&self, binary: &Path) -> Result<String, String> {
        let backup = self.back_up().await?;
        let dir = self.state.data_dir.join("hub-update-rehearsal");
        let result = rehearse_in(&dir, &backup, &machine_id_path(&self.state.data_dir), binary).await;
        if let Err(e) = fs::remove_dir_all(&dir) {
            eprintln!("[hub-update] cannot remove {}: {e}", dir.display());
        }
        result.map_err(|e| format!("The new build could not open a copy of the hub's data: {e}"))
    }

    async fn settle(&mut self, target: &str) -> Settled {
        let state = self.state.clone();
        let updater = state.hub_updater.clone();
        let hold = Hold {
            orchestrator: state.orchestrator.clone(),
            until_exit: false,
        };
        hold.set(UpdateHold::LocalStarts);
        let started = Instant::now();
        let mut checked = Instant::now();
        let mut skip_turns = false;
        loop {
            let turns = state.orchestrator.local_turns_running().await;
            let mut waiting_for = None;
            if turns > 0 && !skip_turns {
                hold.set(UpdateHold::LocalStarts);
                let threads = if turns == 1 { "thread" } else { "threads" };
                waiting_for = Some(format!("{turns} {threads} still working here"));
            } else {
                hold.set(UpdateHold::Everything);
                // why: a turn or merge may have started just before the hold did.
                if state.orchestrator.has_active_merges().await {
                    waiting_for = Some("A merge is finishing".to_string());
                } else if !skip_turns && state.workers.results_being_saved() > 0 {
                    waiting_for = Some("A worker's result is being saved".to_string());
                } else if !skip_turns && state.orchestrator.local_turns_running().await > 0 {
                    continue;
                }
            }
            let Some(waiting_for) = waiting_for else {
                return Settled::Yes(Box::new(hold));
            };
            let detail = if started.elapsed() >= LONG_WAIT {
                format!("{waiting_for}. This has taken over an hour, so new threads here are held up.")
            } else {
                format!("{waiting_for}.")
            };
            updater.show(&state, |status| {
                status.state = HubUpdateState::WaitingForIdle;
                status.detail = Some(detail);
                status.waiting_since.get_or_insert_with(now);
            });

            tokio::select! {
                () = updater.wake.notified() => {}
                () = tokio::time::sleep(self.setup.settle_every) => {}
            }
            if lock(&updater.asked).take() == Some(HubUpdateAction::UpdateNow) {
                skip_turns = true;
            }
            if !self.wanted && !updater.follows_main() {
                return Settled::CalledOff;
            }
            if checked.elapsed() >= self.setup.check_every {
                checked = Instant::now();
                match self.find_target().await {
                    Ok(latest) if latest != target => return Settled::MainMoved,
                    Ok(_) => {}
                    Err(e) => eprintln!("[hub-update] cannot check for updates: {e}"),
                }
            }
        }
    }

    async fn install(&self, target: &str, binary: &Path) -> Result<(), String> {
        self.show(HubUpdateState::Restarting, None);
        self.back_up().await?;
        let state = &self.state;
        let exe = &self.setup.exe;
        let from = self.setup.running_commit.as_deref().unwrap_or("unknown");
        state.workers.set_worker_updates_held(true);
        let swapped = boot_guard::arm(&state.data_dir, exe, from, target).and_then(|()| {
            self_update::swap_in(exe, binary).inspect_err(|_| {
                if let Err(e) = boot_guard::disarm(&state.data_dir) {
                    eprintln!("[hub-update] {e}");
                }
            })
        });
        if let Err(e) = swapped {
            state.workers.set_worker_updates_held(false);
            return Err(e);
        }
        let released = state.workers.release_turns_for_restart(&state.app).await;
        eprintln!("[hub-update] restarting into {target}; {released} thread(s) carry on on workers");
        self.updater().restart.send_replace(true);
        Ok(())
    }
}

async fn rehearse_in(
    dir: &Path,
    backup: &Path,
    machine_id: &Path,
    binary: &Path,
) -> Result<String, String> {
    let at = |e: std::io::Error| format!("{}: {e}", dir.display());
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(at)?;
    }
    fs::create_dir_all(dir).map_err(at)?;
    fs::copy(backup, dir.join("clankers.db")).map_err(at)?;
    fs::copy(machine_id, machine_id_path(dir)).map_err(at)?;
    let run = tokio::process::Command::new(binary)
        .args(["hub", REHEARSE_COMMAND, "--data-dir"])
        .arg(dir)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(REHEARSAL_TIMEOUT, run)
        .await
        .map_err(|_| "it took too long".to_string())?
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let printed = String::from_utf8_lossy(&output.stdout);
    let last = printed.lines().last().unwrap_or_default();
    serde_json::from_str::<Rehearsal>(last)
        .map(|rehearsal| rehearsal.schema)
        .map_err(|e| format!("it answered '{last}': {e}"))
}

/// why: an open connection must not keep the old build running.
pub fn force_restart_soon() {
    std::thread::spawn(|| {
        std::thread::sleep(RESTART_GRACE);
        std::process::exit(RESTART_EXIT);
    });
}
