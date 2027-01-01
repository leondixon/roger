use roger_backend_models::worker_types::AgentProblemKind;
use super::check_log;
use super::host::free_bytes;
use super::source::{self, CopySpec};
use super::wire::{
    BackupReply, CheckAsk, CheckReply, StartAsk, StartReply, CHUNK_BYTES, SHA256_HEADER,
};
use super::HUB_HTTPS_PORT;
use crate::app::ServerState;
use crate::events::ServerEvent;
use crate::mcp::secrets::write_private;
use crate::runtime::providers;
use crate::sync;
use crate::sync::wire::SyncState;
use futures_util::future::join_all;
use roger_protocol::{
    SyncHubConfig, TransferCheck, TransferProblem, TransferReport, TransferState, TransferStatus,
    TransferStep, TransferStepName, TransferStepState,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

const RECORD_FILE: &str = "hub-transfer.json";
const TOKEN_KEY: &str = "hub-transfer/token";
const NEEDED_FREE_BYTES: u64 = 32_000_000_000;
/// why: a "4 GB" board reports less than 4 GB of usable memory.
const NEEDED_TOTAL_RAM_BYTES: u64 = 3_700_000_000;
const NEEDED_AVAILABLE_RAM_BYTES: u64 = 1_000_000_000;
const TARGET_SPARE_BYTES: u64 = 2_000_000_000;
const SPARE_BYTES: u64 = 1_000_000_000;
const QUICK_REQUEST: Duration = Duration::from_secs(120);
/// why: cloning every project and copying a large database both take this long on a slow link.
const SLOW_REQUEST: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "only tests inject faults"))]
pub enum Fault {
    Fail,
    /// why: stops the run where it is, as a crash would, without any undoing.
    Crash,
}

pub type Faults = Arc<dyn Fn(TransferStepName, Moment) -> Option<Fault> + Send + Sync>;

/// why: what a test cannot take from the machine it runs on.
#[derive(Clone)]
pub struct Surroundings {
    pub signed_in_agents: Option<Vec<String>>,
    pub hub_installed_here: Option<bool>,
    pub sync_timeout: Duration,
    pub undo_retry: Duration,
    pub faults: Option<Faults>,
}

impl Default for Surroundings {
    fn default() -> Self {
        Self {
            signed_in_agents: None,
            hub_installed_here: None,
            sync_timeout: Duration::from_secs(10 * 60),
            undo_retry: Duration::from_secs(15),
            faults: None,
        }
    }
}

#[derive(Default)]
pub struct TransferService {
    busy: AtomicBool,
    check_log: Mutex<()>,
    surroundings: Surroundings,
}

impl TransferService {
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn new(surroundings: Surroundings) -> Self {
        Self {
            busy: AtomicBool::new(false),
            check_log: Mutex::default(),
            surroundings,
        }
    }
}

/// why: written before each change, so a restart knows what to undo. It holds no keys.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    status: TransferStatus,
    autopilot: bool,
    queue_paused: bool,
    paused: bool,
    workers_on: Vec<String>,
    handed: Vec<String>,
    start_requested: bool,
    connected: bool,
    previous_hub_setup: Option<roger_backend_models::worker_types::HubSetupRecord>,
    committed: bool,
    hub_machine: String,
    hub_address: Option<String>,
}

struct Mini {
    name: String,
    url: String,
    token: String,
    client: reqwest::Client,
}

fn record_path(state: &ServerState) -> PathBuf {
    state.data_dir.join(RECORD_FILE)
}

fn outgoing_dir(state: &ServerState, id: &str) -> PathBuf {
    state.data_dir.join("hub-transfer-outgoing").join(id)
}

pub fn backup_dir(state: &ServerState, id: &str) -> PathBuf {
    state.data_dir.join("hub-transfer-backups").join(id)
}

fn load(state: &ServerState) -> Result<Option<Record>, String> {
    let path = record_path(state);
    match fs::read(&path) {
        Ok(json) => serde_json::from_slice(&json)
            .map(Some)
            .map_err(|e| format!("parse {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

fn save(state: &ServerState, record: &Record) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    write_private(&record_path(state), &json)?;
    state
        .events
        .publish(ServerEvent::HubTransferUpdated(record.status.clone()));
    Ok(())
}

pub fn status(state: &ServerState) -> Result<Option<TransferStatus>, String> {
    Ok(load(state)?.map(|record| record.status))
}

pub fn connection(state: &ServerState) -> Result<Option<SyncHubConfig>, String> {
    let Some(record) = load(state)?.filter(|r| r.status.state == TransferState::Done) else {
        return Ok(None);
    };
    let token = state.mcp.secrets().get(TOKEN_KEY)?;
    Ok(record
        .hub_address
        .zip(token)
        .map(|(address, token)| SyncHubConfig { address, token }))
}

pub fn forget_connection(state: &ServerState) -> Result<(), String> {
    state.mcp.secrets().remove(TOKEN_KEY)
}

fn under_way(state: TransferState) -> bool {
    matches!(
        state,
        TransferState::Running | TransferState::RollingBack | TransferState::WaitingToUndo
    )
}

fn worker(state: &ServerState, node_id: &str) -> Result<Mini, String> {
    let node = state
        .db
        .get_worker_node(node_id)?
        .ok_or("That worker is no longer paired.")?;
    let token = state
        .mcp
        .secrets()
        .get(&node.token_secret_key)?
        .filter(|token| !token.trim().is_empty())
        .ok_or_else(|| format!("The pairing token for {} is missing.", node.name))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("build the connection to {}: {e}", node.name))?;
    Ok(Mini {
        name: node.name,
        url: node.tailscale_url.trim_end_matches('/').to_string(),
        token: token.trim().to_string(),
        client,
    })
}

async fn send(name: &str, request: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
    let response = request
        .send()
        .await
        .map_err(|e| format!("{name} can't be reached: {}", e.without_url()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body: Value = response.json().await.unwrap_or_default();
    Err(match body["error"].as_str() {
        Some(error) => format!("{name}: {error}"),
        None => format!("{name} answered {status}"),
    })
}

impl Mini {
    fn url(&self, segments: &[&str]) -> Result<reqwest::Url, String> {
        let mut url = reqwest::Url::parse(&self.url)
            .map_err(|e| format!("{} has a bad address: {e}", self.name))?;
        url.path_segments_mut()
            .map_err(|()| format!("{} has a bad address", self.name))?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    fn post(&self, segments: &[&str]) -> Result<reqwest::RequestBuilder, String> {
        Ok(self
            .client
            .post(self.url(segments)?)
            .bearer_auth(&self.token)
            .timeout(SLOW_REQUEST))
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, String> {
        send(&self.name, request)
            .await?
            .json()
            .await
            .map_err(|e| format!("{} sent an answer that can't be read: {e}", self.name))
    }

    async fn put_file(&self, id: &str, relative: &Path, from: &Path) -> Result<(), String> {
        let mut segments = vec!["worker", "hub", id, "files"];
        for part in relative {
            segments.push(
                part.to_str()
                    .ok_or_else(|| format!("{} has an unreadable name", relative.display()))?,
            );
        }
        let url = self.url(&segments)?;
        let failed = |e: std::io::Error| format!("read {}: {e}", relative.display());
        let mut file = fs::File::open(from).map_err(failed)?;
        let mut offset = 0_u64;
        loop {
            let mut chunk = Vec::new();
            (&mut file)
                .take(CHUNK_BYTES as u64)
                .read_to_end(&mut chunk)
                .map_err(failed)?;
            if chunk.is_empty() && offset > 0 {
                return Ok(());
            }
            let length = chunk.len();
            let digest = ring::digest::digest(&ring::digest::SHA256, &chunk);
            let digest: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let request = self
                .client
                .put(url.clone())
                .query(&[("offset", offset)])
                .header(SHA256_HEADER, digest)
                .bearer_auth(&self.token)
                .timeout(SLOW_REQUEST)
                .body(chunk);
            send(&self.name, request).await?;
            offset += length as u64;
            if length < CHUNK_BYTES {
                return Ok(());
            }
        }
    }

    async fn stop(&self, id: &str) -> Result<(), String> {
        let request = self
            .post(&["worker", "hub", id, "stop"])?
            .timeout(QUICK_REQUEST);
        send(&self.name, request).await.map(|_| ())
    }
}

fn gigabytes(bytes: u64) -> u64 {
    bytes / 1_000_000_000
}

fn exact_gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e9)
}

fn listed(items: &[String]) -> String {
    items.join(", ")
}

fn checked(name: &str, ok: bool, detail: String, fix: &str) -> TransferCheck {
    TransferCheck {
        name: name.to_string(),
        ok,
        detail,
        fix: (!ok).then(|| fix.to_string()),
    }
}

async fn signed_in_here(state: &ServerState) -> Result<Vec<String>, String> {
    if let Some(agents) = &state.hub_transfer.surroundings.signed_in_agents {
        return Ok(agents.clone());
    }
    let settings = state.db.get_settings()?;
    let checks = providers::check_all_integrations(&settings).await;
    Ok([
        ("agy", checks.antigravity.available),
        ("claude", checks.claude_code.available),
    ]
    .into_iter()
    .filter(|(_, available)| *available)
    .map(|(id, _)| id.to_string())
    .collect())
}

fn hub_installed_here(state: &ServerState) -> Result<bool, String> {
    match state.hub_transfer.surroundings.hub_installed_here {
        Some(installed) => Ok(installed),
        None => super::host::hub_service_installed(),
    }
}

struct Unanswering {
    ids: Vec<String>,
    switched_on_names: Vec<String>,
}

async fn unanswering_workers(state: &ServerState, target: &str) -> Result<Unanswering, String> {
    let mut nodes = state.db.list_worker_nodes()?;
    nodes.retain(|node| node.id != target);
    let answers = join_all(nodes.iter().map(|node| async {
        match worker(state, &node.id) {
            Ok(other) => state
                .workers
                .probe_node(&other.url, &other.token)
                .await
                .is_ok(),
            Err(_) => false,
        }
    }))
    .await;
    let silent: Vec<_> = nodes
        .into_iter()
        .zip(answers)
        .filter(|(_, answered)| !answered)
        .map(|(node, _)| node)
        .collect();
    Ok(Unanswering {
        ids: silent.iter().map(|node| node.id.clone()).collect(),
        switched_on_names: silent
            .into_iter()
            .filter(|node| node.enabled)
            .map(|node| node.name)
            .collect(),
    })
}

pub async fn check(state: &ServerState, node_id: &str) -> Result<TransferReport, String> {
    let mut report = inspect(state, node_id).await?;
    let saved = state.mcp.secrets().export_prefix("").and_then(|secrets| {
        let _one_at_a_time = state
            .hub_transfer
            .check_log
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        check_log::append(&state.data_dir, &report, secrets.values())
    });
    if let Err(e) = saved {
        report
            .warnings
            .push(format!("These check results were not saved: {e}"));
    }
    Ok(report)
}

async fn inspect(state: &ServerState, node_id: &str) -> Result<TransferReport, String> {
    let mini = worker(state, node_id)?;
    let name = mini.name.clone();
    let mut report = TransferReport {
        node_id: node_id.to_string(),
        target: name.clone(),
        ..Default::default()
    };
    let checks = &mut report.checks;
    let warnings = &mut report.warnings;

    let (this_machine_title, this_machine_lower) = if cfg!(target_os = "macos") {
        ("This Mac", "this Mac")
    } else {
        ("This machine", "this machine")
    };
    let alone = !state.hub_identity.hub && !sync::is_connected(state);
    let installed = hub_installed_here(state)?;
    checks.push(checked(
        this_machine_title,
        alone && !installed,
        if !alone {
            format!("{this_machine_title} already uses or is a hub")
        } else if installed {
            format!("A hub service is installed on {this_machine_lower}")
        } else {
            "Only this Roger holds your threads".to_string()
        },
        &format!("Disconnect in Settings, or run `roger-backend hub uninstall` on {this_machine_lower}."),
    ));

    let probe = match state.workers.probe_node(&mini.url, &mini.token).await {
        Ok(probe) => probe,
        Err(e) => {
            checks.push(checked(
                "Connection",
                false,
                e,
                &format!("Wake {name} and check Tailscale and its worker service."),
            ));
            return Ok(report);
        }
    };
    let same = probe.worker_version == env!("CARGO_PKG_VERSION")
        && probe.commit == crate::hub::build_commit();
    checks.push(checked(
        "Same Roger version",
        same,
        format!(
            "{name} runs {} {}",
            probe.worker_version,
            probe.commit.as_deref().unwrap_or_default()
        ),
        &format!("Update the worker on {name} in Settings, Workers."),
    ));

    let ask = CheckAsk {
        repos: source::repos(state)?,
        github_tokens: state.mcp.secrets().export_prefix("github/")?,
        https_port: HUB_HTTPS_PORT,
    };
    let request = mini.post(&["worker", "hub", "check"])?.json(&ask);
    let reply: CheckReply = match mini.ask(request).await {
        Ok(reply) => reply,
        Err(e) => {
            checks.push(checked(
                "Ready to receive",
                false,
                e,
                &format!("Update the worker on {name} in Settings, Workers."),
            ));
            return Ok(report);
        }
    };

    let is_linux = probe.os.eq_ignore_ascii_case("linux");
    warnings.extend(reply.warnings);

    let size = source::data_size(state)?;
    let min_free = NEEDED_FREE_BYTES.max(size.saturating_mul(2).saturating_add(TARGET_SPARE_BYTES));
    checks.push(checked(
        "Disk space",
        reply.free_bytes >= min_free,
        format!("{name} has {} GB free", gigabytes(reply.free_bytes)),
        &format!(
            "Free up space on {name}; at least {} GB is needed.",
            gigabytes(min_free)
        ),
    ));
    checks.push(checked(
        "Memory",
        reply.total_ram_bytes >= NEEDED_TOTAL_RAM_BYTES
            && reply.available_ram_bytes >= NEEDED_AVAILABLE_RAM_BYTES,
        format!(
            "{name} has {} GB, {} GB available",
            exact_gigabytes(reply.total_ram_bytes),
            exact_gigabytes(reply.available_ram_bytes)
        ),
        &format!("Close apps on {name}; 4 GB with 1 GB available is needed."),
    ));
    let room = free_bytes(&state.data_dir)?;
    checks.push(checked(
        "Room for the backup",
        room >= size.saturating_mul(2).saturating_add(SPARE_BYTES),
        format!("{this_machine_title} has {} GB free", gigabytes(room)),
        &format!("Free up space on {this_machine_lower}."),
    ));
    let here = signed_in_here(state).await?;
    let missing: Vec<(&String, String, String)> = here
        .iter()
        .filter_map(|id| {
            let agent = probe.capabilities.agents.iter().find(|a| &a.id == id);
            if agent.is_some_and(|a| a.logged_in) {
                return None;
            }
            let (reason, fix) = match agent.and_then(|a| a.problem.as_ref()) {
                Some(problem) => {
                    let mut reason = format!("{id} {}", problem.kind.reason());
                    if problem.kind == AgentProblemKind::FailedToRun {
                        reason = format!("{reason} ({})", problem.detail);
                    }
                    (reason, problem.kind.fix(id, &name))
                }
                None => (
                    format!("{id} is unavailable"),
                    format!("Update the worker on {name} in Settings, Workers to see why."),
                ),
            };
            Some((id, reason, fix))
        })
        .collect();
    let any_shared = here.is_empty() || missing.len() < here.len();
    let reasons = missing
        .iter()
        .map(|(_, reason, _)| reason.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let mut fixes: Vec<&str> = missing.iter().map(|(_, _, fix)| fix.as_str()).collect();
    fixes.dedup();
    let fixes = fixes.join(" ");
    let fix = if missing.len() > 1 {
        format!("Get at least one agent working. {fixes}")
    } else {
        fixes
    };
    if any_shared && !missing.is_empty() {
        warnings.push(format!("On {name}: {reasons}"));
    }
    checks.push(checked(
        "Agents signed in",
        any_shared,
        if missing.is_empty() {
            format!("{name} has the same agents as {this_machine_lower}")
        } else if any_shared {
            format!("{name} has some of the agents of {this_machine_lower}")
        } else {
            format!("On {name}: {reasons}")
        },
        &fix,
    ));
    if is_linux && !reply.web_client {
        checks.push(checked(
            "Phone app",
            true,
            "Not built on this Linux machine (hub will run without /m/)".to_string(),
            "",
        ));
        warnings.push(format!(
            "{name} has no built phone app (web/ folder). The hub will work for desktop clients and workers; build it with `scripts/build-web.sh` if you want /m/."
        ));
    } else {
        let phone_problem = if !reply.web_client {
            Some("Its Roger has no phone app")
        } else if reply.tailscale_name.is_none() {
            Some("Tailscale gives it no name")
        } else if !reply.https_port_free {
            Some("HTTPS port 8443 is already in use")
        } else if !reply.funnel_off {
            Some("Tailscale Funnel is on for port 8443")
        } else {
            None
        };
        let phone_fix = if reply.web_client {
            format!("Fix this in Tailscale on {name}, then check again.")
        } else if is_linux {
            format!("Build the phone app on {name} with `scripts/build-web.sh`.")
        } else {
            format!(
                "On {name}, run `/Applications/Roger.app/Contents/MacOS/roger-backend worker install`."
            )
        };
        checks.push(checked(
            "Phone app",
            phone_problem.is_none(),
            phone_problem
                .unwrap_or("Can be served over HTTPS on port 8443")
                .to_string(),
            &phone_fix,
        ));
    }
    let key_path = if is_linux {
        "~/.config/roger/mcp_secrets.key"
    } else {
        "~/.config/roger/keys"
    };
    checks.push(checked(
        "Secret storage",
        reply.secret_store_ok,
        format!("Saved keys are encrypted with a key file on {name}"),
        &format!("Make sure only your user on {name} can read and write {key_path}."),
    ));
    checks.push(checked(
        "Projects",
        reply.unreadable_repos.is_empty(),
        if reply.unreadable_repos.is_empty() {
            format!("{name} can read your GitHub projects")
        } else {
            format!("{name} can't read {}", listed(&reply.unreadable_repos))
        },
        "Add a GitHub token for them in Settings.",
    ));

    let silent = unanswering_workers(state, node_id).await?;
    for worker_name in &silent.switched_on_names {
        warnings.push(format!(
            "{worker_name} did not answer and will catch up when it is back."
        ));
    }
    let busy = source::busy_worker_threads(state, &silent.ids).await?;
    checks.push(checked(
        "No thread working",
        busy.is_empty(),
        if busy.is_empty() {
            "No worker that answers has a turn running".to_string()
        } else {
            format!("Still working: {}", listed(&busy))
        },
        "Wait for them to finish, or stop them.",
    ));
    let on_target = source::unfinished_threads_on(state, node_id)?;
    checks.push(checked(
        "Threads on its worker",
        on_target.is_empty(),
        if on_target.is_empty() {
            format!("No unfinished thread has its files on {name}'s worker")
        } else {
            format!("Unfinished: {}", listed(&on_target))
        },
        "Merge or close them first; that worker is removed.",
    ));
    checks.push(checked(
        "No other hub",
        !reply.hub_service_installed,
        if reply.hub_service_installed {
            format!("A hub service is already installed on {name}")
        } else {
            format!("{name} runs no hub yet")
        },
        &format!("Run `roger-backend hub uninstall` on {name}."),
    ));

    let handed = source::handover_threads(state, node_id)?.len();
    if handed > 0 {
        warnings.push(format!(
            "{handed} unfinished worker thread(s) move to {name}."
        ));
    }
    Ok(report)
}

/// why: must be called from inside the runtime, as the run goes on after the reply.
pub fn start(state: &ServerState, node_id: &str) -> Result<TransferStatus, String> {
    let target = worker(state, node_id)?.name;
    if state.hub_transfer.busy.swap(true, Ordering::SeqCst) {
        return Err("A transfer is already running.".to_string());
    }
    let begun = begin(state, node_id, target);
    let record = match begun {
        Ok(record) => record,
        Err(e) => {
            state.hub_transfer.busy.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    let status = record.status.clone();
    let state = state.clone();
    tokio::spawn(async move {
        run(&state, record).await;
        state.hub_transfer.busy.store(false, Ordering::SeqCst);
    });
    Ok(status)
}

fn begin(state: &ServerState, node_id: &str, target: String) -> Result<Record, String> {
    if load(state)?.is_some_and(|record| under_way(record.status.state)) {
        return Err("A transfer is still being undone.".to_string());
    }
    if connection(state)?.is_some() {
        return Err("The hub has already moved. Open Settings to finish connecting.".to_string());
    }
    state.mcp.secrets().remove(TOKEN_KEY)?;
    let record = Record {
        status: TransferStatus {
            id: Uuid::new_v4().simple().to_string(),
            node_id: node_id.to_string(),
            target,
            state: TransferState::Running,
            steps: TransferStepName::ALL
                .into_iter()
                .map(|name| TransferStep {
                    name,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        },
        ..Default::default()
    };
    save(state, &record)?;
    Ok(record)
}

fn set_step(record: &mut Record, name: TransferStepName, step_state: TransferStepState) {
    if let Some(step) = record.status.steps.iter_mut().find(|s| s.name == name) {
        step.state = step_state;
    }
}

enum Stopped {
    Failed(TransferProblem),
    Crashed,
}

fn trip(state: &ServerState, step: TransferStepName, moment: Moment) -> Result<(), Stopped> {
    let fault = state
        .hub_transfer
        .surroundings
        .faults
        .as_ref()
        .and_then(|faults| faults(step, moment));
    match fault {
        None => Ok(()),
        Some(Fault::Crash) => Err(Stopped::Crashed),
        Some(Fault::Fail) => Err(problem(step, "Stopped by a test.".to_string())),
    }
}

fn problem(step: TransferStepName, what: String) -> Stopped {
    Stopped::Failed(TransferProblem {
        step,
        what,
        fix: "Fix the cause, then run the transfer again.".to_string(),
    })
}

async fn run(state: &ServerState, mut record: Record) {
    match forward(state, &mut record).await {
        Ok(()) => {}
        Err(Stopped::Crashed) => {}
        Err(Stopped::Failed(failure)) => {
            set_step(&mut record, failure.step, TransferStepState::Failed);
            let changed = failure.step != TransferStepName::Check;
            record.status.failure = Some(failure);
            if changed {
                undo(state, &mut record).await;
            } else {
                record.status.state = TransferState::RolledBack;
                if let Err(e) = save(state, &record) {
                    eprintln!("[hub-transfer] could not record the failed check: {e}");
                }
            }
        }
    }
}

async fn forward(state: &ServerState, record: &mut Record) -> Result<(), Stopped> {
    for name in TransferStepName::ALL {
        set_step(record, name, TransferStepState::Running);
        save(state, record).map_err(|e| problem(name, e))?;
        trip(state, name, Moment::Before)?;
        step(state, record, name).await?;
        trip(state, name, Moment::After)?;
        set_step(record, name, TransferStepState::Done);
        save(state, record).map_err(|e| problem(name, e))?;
    }
    finish(state, record)
        .await
        .map_err(|e| problem(TransferStepName::Connect, e))
}

async fn step(
    state: &ServerState,
    record: &mut Record,
    name: TransferStepName,
) -> Result<(), Stopped> {
    let done = match name {
        TransferStepName::Check => return check_step(state, record).await,
        TransferStepName::Pause => pause_step(state, record).await,
        TransferStepName::Backup => backup_step(state, record).await,
        TransferStepName::SwitchOff => switch_off_step(state, record).await,
        TransferStepName::Copy => copy_step(state, record).await,
        TransferStepName::Start => start_step(state, record).await,
        TransferStepName::Connect => connect_step(state, record).await,
        TransferStepName::Unknown => Ok(()),
    };
    done.map_err(|e| problem(name, e))
}

async fn check_step(state: &ServerState, record: &mut Record) -> Result<(), Stopped> {
    let failed = |e| problem(TransferStepName::Check, e);
    let report = check(state, &record.status.node_id).await.map_err(failed)?;
    record.status.warnings = report.warnings.clone();
    match report.checks.into_iter().find(|check| !check.ok) {
        None => Ok(()),
        Some(check) => Err(Stopped::Failed(TransferProblem {
            step: TransferStepName::Check,
            what: format!("{}: {}", check.name, check.detail),
            fix: check.fix.unwrap_or_default(),
        })),
    }
}

async fn pause_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let settings = state.db.get_settings()?;
    record.autopilot = settings.ticket_manager_autopilot;
    record.queue_paused = settings.compute_queue_paused;
    record.paused = true;
    save(state, record)?;
    source::pause(state)
}

async fn backup_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let id = record.status.id.clone();
    let mini = worker(state, &record.status.node_id)?;
    let dest = backup_dir(state, &id);
    let here = state.clone();
    tokio::task::spawn_blocking(move || source::backup(&here, &dest))
        .await
        .map_err(|e| format!("The backup stopped: {e}"))??;
    let request = mini.post(&["worker", "hub", &id, "backup"])?;
    mini.ask::<BackupReply>(request).await.map(|_| ())
}

async fn switch_off_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let silent = unanswering_workers(state, &record.status.node_id).await?;
    let busy = source::busy_worker_threads(state, &silent.ids).await?;
    if !busy.is_empty() {
        return Err(format!("A thread started working: {}", listed(&busy)));
    }
    record.workers_on = state
        .db
        .list_worker_nodes()?
        .into_iter()
        .filter(|node| node.enabled)
        .map(|node| node.id)
        .collect();
    save(state, record)?;
    source::switch_workers_off(state, &record.workers_on).await
}

async fn copy_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let id = record.status.id.clone();
    let node_id = record.status.node_id.clone();
    let mini = worker(state, &node_id)?;
    record.handed = source::handover_threads(state, &node_id)?;
    save(state, record)?;

    let out = outgoing_dir(state, &id);
    let (here, to, handed) = (state.clone(), out.clone(), record.handed.clone());
    record.hub_machine = Uuid::new_v4().to_string();
    save(state, record)?;
    let hub_machine = record.hub_machine.clone();
    let copied = tokio::task::spawn_blocking(move || {
        let source_name = here.effective_machine_name();
        let spec = CopySpec {
            source_machine: here.sync.machine(),
            source_name: &source_name,
            hub_machine: &hub_machine,
            mini_node: &node_id,
            handed: &handed,
        };
        source::safe_copy(&here, &to, &spec)
    })
    .await
    .map_err(|e| format!("The copy stopped: {e}"))??;
    for file in &copied {
        mini.put_file(&id, file, &out.join(file)).await?;
    }
    let keys = source::export_keys(state, &record.status.node_id)?;
    let request = mini
        .client
        .put(mini.url(&["worker", "hub", &id, "keys"])?)
        .bearer_auth(&mini.token)
        .timeout(QUICK_REQUEST)
        .json(&keys);
    send(&mini.name, request).await?;
    Ok(())
}

async fn patch_hub(
    mini: &Mini,
    hub: &SyncHubConfig,
    path: &str,
    body: Value,
) -> Result<(), String> {
    let request = mini
        .client
        .patch(format!("{}{path}", hub.address))
        .bearer_auth(&hub.token)
        .timeout(QUICK_REQUEST)
        .json(&body);
    send(&format!("The hub on {}", mini.name), request)
        .await
        .map(|_| ())
}

fn new_hub(state: &ServerState, record: &Record) -> Result<SyncHubConfig, String> {
    let token = state.mcp.secrets().get(TOKEN_KEY)?;
    record
        .hub_address
        .clone()
        .zip(token)
        .map(|(address, token)| SyncHubConfig { address, token })
        .ok_or_else(|| "The new hub's address was lost.".to_string())
}

async fn start_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let id = record.status.id.clone();
    let mini = worker(state, &record.status.node_id)?;
    record.start_requested = true;
    save(state, record)?;
    let request = mini
        .post(&["worker", "hub", &id, "start"])?
        .json(&StartAsk {
            name: mini.name.clone(),
        });
    let reply: StartReply = mini.ask(request).await?;
    state.mcp.secrets().set(TOKEN_KEY, &reply.token)?;
    record.hub_address = Some(reply.address);
    record.status.warnings.extend(reply.warnings);
    record.status.warnings.dedup();
    if let Some(url) = reply.public_url {
        record
            .status
            .warnings
            .push(format!("Pair your phones again at {url}/m/"));
    }
    save(state, record)?;

    let hub = new_hub(state, record)?;
    for worker_id in record
        .workers_on
        .iter()
        .filter(|w| **w != record.status.node_id)
    {
        patch_hub(
            &mini,
            &hub,
            &format!("/api/workers/{worker_id}"),
            json!({ "enabled": true }),
        )
        .await?;
    }
    Ok(())
}

async fn connect_step(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let mini = worker(state, &record.status.node_id)?;
    let hub = new_hub(state, record)?;
    source::hand_over(state, &record.handed, &record.hub_machine)?;
    if let Some(prev) = crate::hub::setup::clear_for_transfer(state)? {
        record.previous_hub_setup = Some(prev);
    }
    record.connected = true;
    save(state, record)?;
    sync::connect_to(state, &hub.address, &hub.token).await?;

    let deadline = Instant::now() + state.hub_transfer.surroundings.sync_timeout;
    loop {
        let synced = sync::status(state)?;
        match synced.state {
            SyncState::UpToDate if synced.waiting == 0 => break,
            SyncState::Refused | SyncState::NeedsUpdate => {
                return Err(synced
                    .detail
                    .unwrap_or_else(|| "The new hub refused this Mac.".to_string()));
            }
            _ if Instant::now() >= deadline => {
                return Err("This Mac did not finish syncing with the new hub.".to_string());
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    patch_hub(
        &mini,
        &hub,
        "/api/settings",
        json!({
            "ticket_manager_autopilot": record.autopilot,
            "compute_queue_paused": record.queue_paused,
        }),
    )
    .await
}

/// why: once the Mini is told to remove its worker there is no way back, so nothing here fails the run.
async fn finish(state: &ServerState, record: &mut Record) -> Result<(), String> {
    record.committed = true;
    save(state, record)?;
    settle(state, record).await;
    Ok(())
}

async fn settle(state: &ServerState, record: &mut Record) {
    let id = record.status.id.clone();
    let node_id = record.status.node_id.clone();
    let target = record.status.target.clone();
    let mut problems = Vec::new();
    match worker(state, &node_id) {
        Ok(mini) => {
            let committed = match mini.post(&["worker", "hub", &id, "commit"]) {
                Ok(request) => send(&mini.name, request).await.map(|_| ()),
                Err(e) => Err(e),
            };
            match committed {
                Ok(()) => problems.extend(state.workers.delete_node(state, &node_id).await.err()),
                Err(e) => problems.push(format!(
                    "Run `roger-backend worker uninstall` on {target} and remove its worker here ({e})."
                )),
            }
        }
        Err(e)
            if state
                .db
                .get_worker_node(&node_id)
                .is_ok_and(|n| n.is_some()) =>
        {
            problems.push(e)
        }
        Err(_) => {}
    }
    problems.extend(source::restore_settings(state, false, record.queue_paused).err());
    let _ = fs::remove_dir_all(outgoing_dir(state, &id));
    record.status.warnings.extend(problems);
    record.status.state = TransferState::Done;
    for name in TransferStepName::ALL {
        set_step(record, name, TransferStepState::Done);
    }
    if let Err(e) = save(state, record) {
        eprintln!("[hub-transfer] could not record that the transfer finished: {e}");
    }
}

/// why: the new hub must be confirmed stopped before anything here drives a worker again.
async fn undo_once(state: &ServerState, record: &mut Record) -> Result<(), String> {
    let id = record.status.id.clone();
    if record.connected {
        sync::leave_hub(state).await;
        record.connected = false;
    }
    if let Some(prev) = record.previous_hub_setup.take() {
        let _ = crate::hub::setup::restore_for_transfer(state, Some(prev)).await;
    }
    let stopped = match worker(state, &record.status.node_id) {
        Ok(mini) => mini.stop(&id).await,
        Err(e) => Err(e),
    };
    if record.start_requested {
        stopped?;
        record.start_requested = false;
        save(state, record)?;
    }
    if !record.handed.is_empty() {
        source::take_back(state, &record.handed)?;
        record.handed.clear();
    }
    for id in &record.workers_on {
        let _ = state.db.set_worker_node_moved_to_hub(id, None);
    }
    source::switch_workers_on(state, &record.workers_on).await?;
    record.workers_on.clear();
    if record.paused {
        source::restore_settings(state, record.autopilot, record.queue_paused)?;
        record.paused = false;
    }
    state.mcp.secrets().remove(TOKEN_KEY)?;
    record.hub_address = None;
    let _ = fs::remove_dir_all(outgoing_dir(state, &id));
    Ok(())
}

async fn undo(state: &ServerState, record: &mut Record) {
    record.status.state = TransferState::RollingBack;
    loop {
        if let Err(e) = save(state, record) {
            eprintln!("[hub-transfer] could not record the rollback: {e}");
        }
        let Err(error) = undo_once(state, record).await else {
            break;
        };
        eprintln!("[hub-transfer] the rollback will be tried again: {error}");
        record.status.state = TransferState::WaitingToUndo;
        if let Err(e) = save(state, record) {
            eprintln!("[hub-transfer] could not record the rollback: {e}");
        }
        tokio::time::sleep(state.hub_transfer.surroundings.undo_retry).await;
    }
    record.status.state = TransferState::RolledBack;
    for step in &mut record.status.steps {
        if step.state == TransferStepState::Done && step.name != TransferStepName::Check {
            step.state = TransferStepState::Undone;
        }
    }
    if let Err(e) = save(state, record) {
        eprintln!("[hub-transfer] could not record the rollback: {e}");
    }
}

/// why: a transfer cut short by a restart is rolled back, unless it was already past the point of return.
pub fn recover(state: &ServerState) {
    let record = match load(state) {
        Ok(Some(record)) if under_way(record.status.state) => record,
        Ok(_) => return,
        Err(e) => {
            eprintln!("[hub-transfer] could not read the last transfer: {e}");
            return;
        }
    };
    if state.hub_transfer.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let mut record = record;
        if record.committed {
            settle(&state, &mut record).await;
        } else {
            if record.status.failure.is_none() {
                let step = record
                    .status
                    .steps
                    .iter()
                    .find(|s| s.state == TransferStepState::Running)
                    .map_or(TransferStepName::Check, |s| s.name);
                set_step(&mut record, step, TransferStepState::Failed);
                record.status.failure = Some(TransferProblem {
                    step,
                    what: "Roger stopped during the transfer.".to_string(),
                    fix: "Run the transfer again.".to_string(),
                });
            }
            undo(&state, &mut record).await;
        }
        state.hub_transfer.busy.store(false, Ordering::SeqCst);
    });
}
