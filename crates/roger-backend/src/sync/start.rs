use super::hub_side::welcome;
use super::link::{Link, StartError};
use super::wire::StartAsk;
use super::{caller, files, refuse, SyncService};
use crate::app::{ServerState, AuthContext};
use crate::coordination::orchestrator::spawn::{
    spawn_for_member, HubStart, SpawnTaskError, SpawnTaskRequest,
};
use crate::coordination::orchestrator::store;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use std::collections::BTreeSet;
use std::time::Duration;
use uuid::Uuid;

const ARRIVES_WITHIN: Duration = Duration::from_secs(10);

impl SyncService {
    /// why: a thread stays on the Mac it starts on, so one made on the hub outlives this Mac sleeping.
    pub(crate) async fn start_on_hub(
        &self,
        state: &ServerState,
        thread: SpawnTaskRequest,
    ) -> Result<HubStart, SpawnTaskError> {
        let declined = |why: &str| Ok(HubStart::Declined(why.to_string()));
        let hub_away = || {
            Ok(HubStart::HubAway(
                "Hub is away. Choose This Mac to start it locally.".to_string(),
            ))
        };
        if state.is_hub() {
            return declined("This Roger is the hub.");
        }
        let (Some(link), Ok(journal)) = (self.link(), self.journal()) else {
            return declined("This Mac is not connected to a hub.");
        };
        if !self.is_reachable() {
            return hub_away();
        }
        let caller = caller(state, &journal).map_err(SpawnTaskError::Internal)?;
        let mut names = BTreeSet::new();
        let text = serde_json::to_string(&thread).map_err(|e| SpawnTaskError::Internal(e.to_string()))?;
        files::named_in(&text, &mut names);
        if let Err(e) = files::send(state, &link, names).await {
            eprintln!("[sync] the hub did not take the files: {}", e.text());
            if matches!(e, super::link::LinkError::Unreachable(_)) {
                return hub_away();
            }
            return declined(&format!("It did not take the files. {}", e.text()));
        }
        let ask = StartAsk {
            caller,
            id: format!("sstart_{}", Uuid::new_v4()),
            thread,
        };
        let mut outcome = match ask_hub(&link, &ask).await? {
            HubStart::Started(outcome) => outcome,
            HubStart::Declined(why) => return Ok(HubStart::Declined(why)),
            HubStart::HubAway(why) => return Ok(HubStart::HubAway(why)),
        };
        if let Some(task) = self.arrived_from_hub(state, &outcome.task.id).await? {
            outcome.task = task;
        }
        Ok(HubStart::Started(outcome))
    }

    async fn arrived_from_hub(
        &self,
        state: &ServerState,
        task_id: &str,
    ) -> Result<Option<crate::coordination::orchestrator::types::OrchTask>, SpawnTaskError> {
        self.nudge();
        let until = tokio::time::Instant::now() + ARRIVES_WITHIN;
        loop {
            let task = store::get_task(&state.db, task_id).map_err(SpawnTaskError::Internal)?;
            if task.is_some() || tokio::time::Instant::now() >= until {
                return Ok(task);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

async fn ask_hub(link: &Link, ask: &StartAsk) -> Result<HubStart, SpawnTaskError> {
    let first = match link.start(ask).await {
        Ok(outcome) => return Ok(HubStart::Started(Box::new(outcome))),
        Err(StartError::Unreachable) => {
            return Ok(HubStart::HubAway(
                "Hub is away. Choose This Mac to start it locally.".to_string(),
            ));
        }
        Err(StartError::NotStarted(why)) => {
            eprintln!("[sync] the hub did not start the thread: {why}");
            return Ok(HubStart::Declined(why));
        }
        Err(StartError::Unknown(why)) => why,
    };
    match link.start(ask).await {
        Ok(outcome) => Ok(HubStart::Started(Box::new(outcome))),
        Err(_) => Err(SpawnTaskError::Conflict(format!(
            "The hub may have started this thread ({first}). Look for it before trying again."
        ))),
    }
}

/// why: finished even if the caller goes away, so a repeated ask finds the thread.
pub(super) async fn take(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<crate::app::MemberDevice>>,
    Json(ask): Json<StartAsk>,
) -> Response {
    if let Err(refused) = welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        return refused;
    }
    let work = tokio::spawn(async move {
        let mut started = state.sync.started.lock().await;
        if let Some(outcome) = started.get(&ask.id) {
            return Ok(outcome.clone());
        }
        let thread = SpawnTaskRequest {
            consume_pending_launcher_node: false,
            started_from: Some(ask.caller.name),
            ..ask.thread
        };
        let outcome = spawn_for_member(&state, thread).await?;
        started.insert(ask.id, outcome.clone());
        state.sync.nudge();
        Ok::<_, SpawnTaskError>(outcome)
    });
    match work.await {
        Ok(Ok(outcome)) => Json(outcome).into_response(),
        Ok(Err(e)) => refuse(e.status_code(), e.into_message()),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("it stopped: {e}")),
    }
}
