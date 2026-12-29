use crate::coordination::state::AppState;
use crate::vault::drops::{
    DropContents, PreparedDrop, HANDOVER_DROP_PREFIX, KEYS_DONE_ENV, KEY_FILE_ENV_PREFIX,
};
use crate::vault::REUSED_LOGIN_KEY;
use roger_protocol::TerminalTarget;
use roger_runtime::acp_transport::{is_forbidden_injected_env_key, validate_runtime_env_name};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use uuid::Uuid;

const STATUS_KEY: &str = "STATUS";
const MAX_KEYS: usize = 8;
const WORKER_FILE_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone)]
struct Run {
    id: String,
    task_id: String,
    target: TerminalTarget,
    status_drop: String,
    key_drops: Vec<(String, String)>,
}

impl Run {
    fn drop_ids(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.status_drop).chain(self.key_drops.iter().map(|(_, id)| id))
    }
}

pub(crate) struct PreparedRun {
    pub run_id: String,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Handover {
    Gone,
    Waiting,
    Refused(String),
    Passed { task_id: String, keys: Vec<String> },
}

#[derive(Clone, Default)]
pub(crate) struct TerminalHandovers {
    runs: Arc<tokio::sync::Mutex<HashMap<String, Run>>>,
    passed: Arc<Mutex<HashMap<String, BTreeMap<String, String>>>>,
}

pub(crate) fn validate_expected_keys(raw: &[String], command: Option<&str>) -> Result<Vec<String>, String> {
    let mut keys: Vec<String> = Vec::new();
    for name in raw {
        let key = validate_runtime_env_name(name)?;
        if key != REUSED_LOGIN_KEY && is_forbidden_injected_env_key(&key) {
            return Err(format!("'{key}' is reserved and cannot be passed to a thread."));
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    if keys.len() > MAX_KEYS {
        return Err(format!("At most {MAX_KEYS} keys can be passed from one terminal."));
    }
    for key in &keys {
        let file = format!("{KEY_FILE_ENV_PREFIX}{key}");
        if !command.is_some_and(|command| command.contains(&file)) {
            return Err(format!(
                "'command' must write {key} to \"${file}\", for example: some-login --raw > \"${file}\""
            ));
        }
    }
    Ok(keys)
}

pub(crate) fn report_when_done(command: &str) -> String {
    format!("{command} && echo 0 > \"${KEYS_DONE_ENV}\" || echo 1 > \"${KEYS_DONE_ENV}\"")
}

async fn on_worker<T>(call: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(WORKER_FILE_TIMEOUT, call)
        .await
        .map_err(|_| "the worker did not answer in time; it may need an update".to_string())?
}

async fn prepare_file(
    state: &AppState,
    target: &TerminalTarget,
    task_id: &str,
    drop_id: &str,
) -> Result<PreparedDrop, String> {
    match target {
        TerminalTarget::Worker { node_id } => {
            on_worker(state.workers.vault_prepare_drop(node_id, task_id, drop_id)).await
        }
        _ => state.vault.drops().prepare_drop(task_id, Some(drop_id)),
    }
}

async fn read_file(
    state: &AppState,
    run: &Run,
    drop_id: &str,
    key: &str,
) -> Result<DropContents, String> {
    match &run.target {
        TerminalTarget::Worker { node_id } => {
            on_worker(state.workers.vault_read_drop(node_id, &run.task_id, drop_id, Some(key))).await
        }
        _ => state.vault.drops().read_drop(&run.task_id, drop_id, Some(key)),
    }
}

async fn shred_files(state: &AppState, run: &Run) {
    for drop_id in run.drop_ids() {
        let shredded = match &run.target {
            TerminalTarget::Worker { node_id } => {
                on_worker(state.workers.vault_shred_drop(node_id, &run.task_id, drop_id)).await
            }
            _ => state.vault.drops().shred_drop(&run.task_id, drop_id),
        };
        if let Err(err) = shredded {
            eprintln!("[terminal-handover] could not shred {drop_id}: {err}");
        }
    }
}

impl TerminalHandovers {
    pub async fn prepare(
        &self,
        state: &AppState,
        card_id: &str,
        task_id: &str,
        target: &TerminalTarget,
        keys: &[String],
    ) -> Result<PreparedRun, String> {
        self.finish(state, card_id, None).await;
        let new_id = || format!("{HANDOVER_DROP_PREFIX}{}", Uuid::new_v4().simple());
        let run = Run {
            id: Uuid::new_v4().to_string(),
            task_id: task_id.to_string(),
            target: target.clone(),
            status_drop: new_id(),
            key_drops: keys.iter().map(|key| (key.clone(), new_id())).collect(),
        };
        let files = std::iter::once((KEYS_DONE_ENV.to_string(), &run.status_drop)).chain(
            run.key_drops
                .iter()
                .map(|(key, id)| (format!("{KEY_FILE_ENV_PREFIX}{key}"), id)),
        );
        let mut env = BTreeMap::new();
        for (name, drop_id) in files {
            match prepare_file(state, target, task_id, drop_id).await {
                Ok(file) => env.insert(name, file.path),
                Err(err) => {
                    shred_files(state, &run).await;
                    return Err(err);
                }
            };
        }
        let run_id = run.id.clone();
        self.runs.lock().await.insert(card_id.to_string(), run);
        Ok(PreparedRun { run_id, env })
    }

    pub async fn collect(&self, state: &AppState, card_id: &str, run_id: Option<&str>) -> Handover {
        let mut runs = self.runs.lock().await;
        let Some(run) = runs
            .get(card_id)
            .filter(|run| run_id.is_none_or(|id| id == run.id))
        else {
            return Handover::Gone;
        };
        match read_file(state, run, &run.status_drop, STATUS_KEY).await {
            Err(_) => return Handover::Waiting,
            Ok(status) if status.value != "0" => {
                return Handover::Refused("The command failed, so nothing was passed.".into());
            }
            Ok(_) => {}
        }
        let mut values = BTreeMap::new();
        for (key, drop_id) in &run.key_drops {
            match read_file(state, run, drop_id, key).await {
                Ok(contents) => values.insert(key.clone(), contents.value),
                Err(err) => {
                    return Handover::Refused(format!("Nothing was passed. {key}: {err}."));
                }
            };
        }
        shred_files(state, run).await;
        let task_id = run.task_id.clone();
        runs.remove(card_id);
        let keys = values.keys().cloned().collect();
        self.passed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(task_id.clone())
            .or_default()
            .extend(values);
        Handover::Passed { task_id, keys }
    }

    pub async fn finish(&self, state: &AppState, card_id: &str, run_id: Option<&str>) {
        let run = {
            let mut runs = self.runs.lock().await;
            if runs
                .get(card_id)
                .is_none_or(|run| run_id.is_some_and(|id| id != run.id))
            {
                return;
            }
            runs.remove(card_id)
        };
        if let Some(run) = run {
            shred_files(state, &run).await;
        }
    }

    pub fn env_for_task(&self, task_id: &str) -> BTreeMap<String, String> {
        self.passed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(task_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn forget_task(&self, task_id: &str) {
        self.passed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(task_id);
    }
}
