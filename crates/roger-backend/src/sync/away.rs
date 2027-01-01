use super::catalog::Subject;
use super::link::{Link, LinkError};
use super::wire::{OutcomeState, Request as Synced};
use super::requests::Ending;
use super::{arrivals, caller, clashes, files, hold, refuse, requests};
use crate::app::{ServerState, AuthContext};
use crate::coordination::orchestrator::home::{away_home, AwayHome};
use crate::coordination::orchestrator::store;
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use roger_phone::wire::VIEW_PATH;
use roger_protocol::DeleteTaskResponse;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const END_ANSWER: Duration = Duration::from_secs(30);

/// why: one place decides what happens to a thread that runs elsewhere, so no route can forget to.
pub async fn away_middleware(
    State(state): State<ServerState>,
    request: Request,
    next: Next,
) -> Response {
    let by_agent = matches!(
        request.extensions().get::<AuthContext>(),
        Some(AuthContext::AgentSession(_))
    );
    // why: a phone's view runs in this process, whichever machine its threads are on.
    if by_agent || request.uri().path() == VIEW_PATH {
        return next.run(request).await;
    }
    let path = request.uri().path().to_string();
    let method = request.method().clone();
    if path.starts_with("/api/workers/pair-cards")
        && state.machine_role() == roger_protocol::MachineRole::Member
    {
        let body = if matches!(method, Method::GET | Method::HEAD | Method::DELETE) {
            None
        } else {
            match json_body(request).await {
                Ok(Value::Null) => None,
                Ok(v) => Some(v),
                Err(refused) => return refused,
            }
        };
        let reqwest_method =
            reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
        let timeout = if path.ends_with("/pair") || path.ends_with("/probe") {
            None
        } else {
            Some(state.sync.forward_timeout())
        };
        let resp =
            super::forward_to_hub_with_timeout(&state, reqwest_method, &path, body, timeout).await;
        if resp.status().is_success() && path.ends_with("/pair") {
            let _ = super::refresh_hub_workers(&state).await;
        }
        return resp;
    }
    match (&method, path.as_str()) {
        (&Method::GET, "/api/permissions" | "/api/approvals") => {
            return with_asks_from_hub(&state, &path, next.run(request).await).await;
        }
        (&Method::POST, _) => {
            if let Some(link) = asked_at_hub(&state, &path) {
                return pass_on(&link, request).await;
            }
        }
        _ => {}
    }
    // why: until syncing has been turned on, every thread is here and nothing needs looking up.
    if state.sync.journal().is_ok() {
        if let Some(proposal_id) = away_proposal_start_id(&method, &path) {
            if let Some((home, target_task_id)) = away_send_message_target(&state, proposal_id) {
                return start_away_send_message_proposal(
                    &state,
                    proposal_id,
                    &home,
                    &target_task_id,
                    request,
                )
                .await;
            }
        }
    }
    let subject = state.sync.journal().ok().and_then(|_| subject_of(&path));
    let Some((subject, id)) = subject else {
        return next.run(request).await;
    };
    let found = state.db.with_conn(|conn| {
        let Some(task_id) = subject.task_id(conn, &id)? else {
            return Ok(None);
        };
        Ok(Some((away_home(conn, &task_id)?, task_id)))
    });
    let (home, task_id) = match found {
        Ok(Some((home, task_id))) => (home, task_id),
        Ok(None) => return next.run(request).await,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(home) = home else {
        return settle_or_run(&state, subject, &id, &method, &path, request, next).await;
    };
    if method == Method::GET && is_synced_read(&path) {
        return next.run(request).await;
    }
    if let Some((ending, id)) = Ending::of(method.as_str(), &path) {
        return end_away(&state, &home, &id, ending).await;
    }
    if requests::target_of(method.as_str(), &path).is_some() {
        return act_away(&state, &home, &task_id, &method, &path, request).await;
    }
    if path.ends_with("/run-terminal") {
        return refuse(
            StatusCode::CONFLICT,
            format!(
                "This would run in a terminal on {}. Open Roger there to do that.",
                home.name
            ),
        );
    }
    let link = state
        .sync
        .link()
        .filter(|_| state.sync.hub_id().as_deref() == Some(home.machine.as_str()));
    match link {
        Some(link) => pass_on(&link, request).await,
        None => refuse(
            StatusCode::CONFLICT,
            format!(
                "This thread runs on {}. Open Roger there to do that.",
                home.name
            ),
        ),
    }
}

/// why: agents reach threads through tools and not routes, so tools need the same rule.
pub async fn away_tool(
    state: &ServerState,
    tool: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    state.sync.journal().ok()?;
    if matches!(tool, "task_get" | "status_get" | "task_list") {
        return None;
    }
    let named = |key: &str| args[key].as_str().filter(|id| !id.is_empty());
    let one = [
        "task_id",
        "id",
        "parent_task_id",
        "decision_id",
        "artifact_id",
    ];
    let ids: Vec<&str> = one
        .into_iter()
        .filter_map(named)
        .chain(
            args["task_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .collect();
    let found = state.db.with_conn(|conn| {
        for id in ids {
            for subject in [Subject::Task, Subject::Decision, Subject::Artifact] {
                let Some(task_id) = subject.task_id(conn, id)? else {
                    continue;
                };
                if let Some(home) = away_home(conn, &task_id)? {
                    return Ok(Some((home, task_id)));
                }
            }
        }
        Ok(None)
    });
    let (home, task_id) = match found {
        Ok(found) => found?,
        Err(e) => return Some(Err(e)),
    };
    match tool {
        "task_send" => {
            let content = named("content").or_else(|| named("prompt"))?;
            Some(send_from_tool(state, &home, &task_id, content).await)
        }
        "task_cancel" => Some(end_from_tool(state, &home, &task_id, Ending::Cancel).await),
        "task_stop" => Some(end_from_tool(state, &home, &task_id, Ending::Stop).await),
        "task_delete" => Some(end_from_tool(state, &home, &task_id, Ending::Delete).await),
        _ => Some(Err(format!(
            "This thread runs on {}, so that can't be done from here. You can read it with task_get or write to it with task_send.",
            home.name
        ))),
    }
}

async fn end_from_tool(
    state: &ServerState,
    home: &AwayHome,
    task_id: &str,
    ending: Ending,
) -> Result<Value, String> {
    let (status, body) = read_answer(end_away(state, home, task_id, ending).await).await?;
    if status.is_success() {
        Ok(json!({ "result": body, "runs_on": home.name }))
    } else {
        Err(refusal_in(&body))
    }
}

async fn read_answer(answer: Response) -> Result<(StatusCode, Value), String> {
    let status = answer.status();
    let bytes = to_bytes(answer.into_body(), MAX_BODY_BYTES)
        .await
        .map_err(|e| e.to_string())?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or_default()))
}

fn refusal_in(body: &Value) -> String {
    body["error"]
        .as_str()
        .unwrap_or("It was refused.")
        .to_string()
}

/// why: ending a thread twice does no harm, so an answer that got lost is simply asked for again.
async fn end_away(state: &ServerState, home: &AwayHome, id: &str, ending: Ending) -> Response {
    let link = state.sync.link();
    if link.is_none() && !state.hub_identity.hub {
        return refuse(
            StatusCode::CONFLICT,
            format!(
                "This thread runs on {}. Connect this machine to the hub to {}.",
                home.name,
                ending.what()
            ),
        );
    }
    let hub = state.sync.hub_id();
    let at_hub = hub.as_deref().is_none_or(|hub| hub == home.machine);
    if let Some(link) = link.filter(|_| at_hub) {
        if let Some(answer) = end_now(state, &link, id, ending, hub.is_some()).await {
            return answer;
        }
    }
    match end_later(state, home, id, ending) {
        Ok(answer) => answer,
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// why: the hub's plain routes work across versions, while syncing stops when they differ.
async fn end_now(
    state: &ServerState,
    link: &Link,
    id: &str,
    ending: Ending,
    hub_is_known: bool,
) -> Option<Response> {
    let (method, path) = ending.route(id);
    let answer = link
        .request(method, &path)
        .timeout(END_ANSWER)
        .send()
        .await
        .ok()?;
    let status = answer.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Some(refuse(
            StatusCode::BAD_GATEWAY,
            "The hub did not accept the token. Pair this machine with it again in Settings, Workers, Hub.",
        ));
    }
    let gone = matches!(
        status,
        StatusCode::NOT_FOUND
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    );
    if gone || (!status.is_success() && !hub_is_known) {
        return None;
    }
    let body: Value = answer.json().await.ok()?;
    if status.is_success() {
        if let Err(e) = show_ended(state, id, ending, &body) {
            eprintln!("[sync] could not show what the hub did: {e}");
        }
        state.sync.nudge();
    }
    Some((status, Json(body)).into_response())
}

/// why: while syncing is stopped the hub's own rows cannot arrive, and the old copy would come back.
fn show_ended(
    state: &ServerState,
    id: &str,
    ending: Ending,
    body: &Value,
) -> Result<(), String> {
    if state.sync.is_reachable() || body["waiting_for"].is_string() {
        return Ok(());
    }
    let journal = state.sync.journal()?;
    if ending == Ending::Delete {
        let deleted: BTreeSet<&str> = body["deleted_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .chain([id])
            .collect();
        state.db.with_conn(|conn| {
            journal
                .without_recording(conn, || {
                    for id in &deleted {
                        conn.execute("DELETE FROM orch_tasks WHERE id=?1", [id])?;
                    }
                    Ok(())
                })
                .map_err(|e| e.to_string())
        })?;
        for id in deleted {
            arrivals::announce_deleted(state, id);
        }
        return Ok(());
    }
    let task = if ending == Ending::CancelMerge {
        &body["task"]
    } else {
        body
    };
    state.db.with_conn(|conn| {
        journal
            .without_recording(conn, || {
                conn.execute(
                    "UPDATE orch_tasks SET status=COALESCE(?2,status), merge_queued=?3,
                        current_activity=?4 WHERE id=?1",
                    rusqlite::params![
                        id,
                        task["status"].as_str(),
                        task["merge_queued"].as_bool().unwrap_or(false),
                        task["current_activity"].as_str()
                    ],
                )?;
                Ok(())
            })
            .map_err(|e| e.to_string())
    })?;
    arrivals::announce_subject(state, Subject::Task, id)
}

fn end_later(
    state: &ServerState,
    home: &AwayHome,
    id: &str,
    ending: Ending,
) -> Result<Response, String> {
    let (method, path) = ending.route(id);
    let synced = requests::new_request(state, id, method.as_str(), &path, Value::Null)?;
    state.db.with_conn(|conn| {
        if requests::waiting_already(conn, method.as_str(), &path)? {
            return Ok(());
        }
        requests::remember(conn, &synced)?;
        requests::show(&state.sync, conn, &synced).map(|_| ())
    })?;
    arrivals::announce_subject(state, Subject::Task, id)?;
    state.sync.nudge();
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(refuse(StatusCode::NOT_FOUND, "It is no longer here."));
    };
    Ok(match ending {
        Ending::Cancel | Ending::Stop => Json(task).into_response(),
        Ending::CancelMerge => Json(json!({
            "queued": task.merge_queued,
            "merging": task.merge_in_progress,
            "cancelled": false,
            "task": task,
            "waiting_for": home.name,
        }))
        .into_response(),
        Ending::Delete => Json(DeleteTaskResponse {
            id: id.to_string(),
            waiting_for: Some(home.name.clone()),
            ..DeleteTaskResponse::default()
        })
        .into_response(),
    })
}

fn away_proposal_start_id<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if method != Method::POST {
        return None;
    }
    let rest = path.strip_prefix("/api/orchestrator/thread-proposals/")?;
    let id = rest.strip_suffix("/start")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

fn away_send_message_target(state: &ServerState, proposal_id: &str) -> Option<(AwayHome, String)> {
    let proposal = store::get_thread_proposal(&state.db, proposal_id).ok().flatten()?;
    if proposal.kind != crate::coordination::orchestrator::types::ThreadProposalKind::SendMessage {
        return None;
    }
    let target_task_id = proposal
        .target_task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let home = state
        .db
        .with_conn(|conn| away_home(conn, &target_task_id))
        .ok()
        .flatten()?;
    Some((home, target_task_id))
}

async fn start_away_send_message_proposal(
    state: &ServerState,
    proposal_id: &str,
    home: &AwayHome,
    target_task_id: &str,
    request: Request,
) -> Response {
    use crate::coordination::orchestrator::types::{
        OrchEvent, OrchTask, ThreadProposalDeliveryOutcome, ThreadProposalStatus,
    };
    use roger_protocol::PatchThreadProposalBody;

    let body = match to_bytes(request.into_body(), MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let patch_body: PatchThreadProposalBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        PatchThreadProposalBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => return refuse(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let existing = match store::get_thread_proposal(&state.db, proposal_id) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return refuse(
                StatusCode::NOT_FOUND,
                format!("Thread proposal '{proposal_id}' not found"),
            )
        }
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if existing.status != ThreadProposalStatus::Pending {
        return refuse(
            StatusCode::CONFLICT,
            format!(
                "Thread proposal '{proposal_id}' is already {}",
                existing.status.as_str()
            ),
        );
    }
    if patch_body.title.is_some() || patch_body.prompt.is_some() {
        if let Err(e) = store::update_thread_proposal(
            &state.db,
            proposal_id,
            store::UpdateThreadProposalParams {
                title: patch_body.title.as_deref(),
                prompt: patch_body.prompt.as_deref(),
                ..Default::default()
            },
        ) {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    }

    let claimed = match store::claim_thread_proposal_for_start(&state.db, proposal_id) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return refuse(
                StatusCode::CONFLICT,
                format!("Thread proposal '{proposal_id}' is already started or dismissed"),
            )
        }
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let path = format!("/api/orchestrator/tasks/{target_task_id}/send");
    let send_req = Request::new(Body::from(
        json!({ "content": claimed.prompt, "attachments": [] }).to_string(),
    ));
    let answer = act_away(state, home, target_task_id, &Method::POST, &path, send_req).await;
    let status = answer.status();
    let bytes = match to_bytes(answer.into_body(), MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            let _ = store::release_thread_proposal_start_claim(&state.db, proposal_id);
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
    };
    if !status.is_success() {
        let _ = store::release_thread_proposal_start_claim(&state.db, proposal_id);
        let err_body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let msg = err_body["error"]
            .as_str()
            .unwrap_or("The remote machine refused the message.")
            .to_string();
        return refuse(status, msg);
    }

    let task: OrchTask = match serde_json::from_slice(&bytes) {
        Ok(task) => task,
        Err(e) => {
            let _ = store::release_thread_proposal_start_claim(&state.db, proposal_id);
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Invalid away task response: {e}"),
            );
        }
    };

    let updated = match store::complete_thread_proposal_send(
        &state.db,
        proposal_id,
        ThreadProposalDeliveryOutcome::Queued,
    ) {
        Ok(Some(p)) => p,
        Ok(None) => claimed,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state.orchestrator.publish_event(
        state,
        OrchEvent::ThreadProposalUpdated {
            proposal: Box::new(updated.clone()),
        },
    );
    Json(json!({
        "proposal": updated,
        "task": task,
    }))
    .into_response()
}

async fn send_from_tool(
    state: &ServerState,
    home: &AwayHome,
    task_id: &str,
    content: &str,
) -> Result<Value, String> {
    let path = format!("/api/orchestrator/tasks/{task_id}/send");
    let request = Request::new(Body::from(json!({ "content": content }).to_string()));
    let answer = act_away(state, home, task_id, &Method::POST, &path, request).await;
    let (status, body) = read_answer(answer).await?;
    if status.is_success() {
        Ok(json!({ "task": body, "runs_on": home.name }))
    } else {
        Err(refusal_in(&body))
    }
}

fn subject_of(path: &str) -> Option<(Subject, String)> {
    let mut parts = path.strip_prefix("/api/orchestrator/")?.split('/');
    let subject = match parts.next()? {
        "tasks" => Subject::Task,
        "decisions" => Subject::Decision,
        "artifacts" => Subject::Artifact,
        "annotations" => Subject::Annotation,
        "plan-replies" => Subject::PlanReply,
        _ => return None,
    };
    let id = parts.next().filter(|id| !id.is_empty())?;
    Some((subject, id.to_string()))
}

/// why: these come from synced rows, so they work while the other Mac is away.
fn is_synced_read(path: &str) -> bool {
    let parts: Vec<&str> = path
        .trim_start_matches("/api/orchestrator/")
        .split('/')
        .collect();
    matches!(
        parts.as_slice(),
        ["tasks" | "artifacts", _]
            | ["artifacts", _, "revisions" | "annotations" | "side-chats"]
            | ["decisions", _, "chat" | "side-chats"]
    )
}

async fn json_body(request: Request) -> Result<Value, Response> {
    let bytes = to_bytes(request.into_body(), MAX_BODY_BYTES)
        .await
        .map_err(|_| refuse(StatusCode::PAYLOAD_TOO_LARGE, "That is too large to send."))?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| refuse(StatusCode::BAD_REQUEST, format!("Invalid request: {e}")))
}

async fn settle_or_run(
    state: &ServerState,
    subject: Subject,
    id: &str,
    method: &Method,
    path: &str,
    request: Request,
    next: Next,
) -> Response {
    let answers = subject == Subject::Decision
        && *method == Method::POST
        && (path.ends_with("/resolve") || path.ends_with("/dismiss"));
    match answers.then(|| clashes::is_clash(state, id)).transpose() {
        Ok(Some(true)) => {}
        Ok(_) => return next.run(request).await,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    match clashes::settle(state, id, &body, path.ends_with("/dismiss")).await {
        Ok(decision) => {
            state.sync.nudge();
            Json(decision).into_response()
        }
        Err((status, error)) => refuse(status, error),
    }
}

async fn act_away(
    state: &ServerState,
    home: &AwayHome,
    task_id: &str,
    method: &Method,
    path: &str,
    request: Request,
) -> Response {
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    if let Some(problem) = problem_with(path, &body) {
        return refuse(StatusCode::BAD_REQUEST, problem);
    }
    let failed = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    let synced = match requests::new_request(state, task_id, method.as_str(), path, body) {
        Ok(synced) => synced,
        Err(e) => return failed(e),
    };
    // why: saved before it is sent, so a lost answer or a crash here still leaves it to sync.
    if let Err(e) = state.db.with_conn(|conn| requests::remember(conn, &synced)) {
        return failed(e);
    }
    let link = state.sync.link().filter(|_| {
        state.sync.is_reachable() && state.sync.hub_id().as_deref() == Some(home.machine.as_str())
    });
    if let Some(link) = link {
        match act_now(state, &link, &synced).await {
            Ok(Some(answer)) => {
                if let Err(e) = state
                    .db
                    .with_conn(|conn| requests::forget(conn, &synced.id))
                {
                    eprintln!("[sync] could not clear a finished change: {e}");
                }
                return answer;
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!(
                    "[sync] {} did not answer at once: {}",
                    home.name,
                    error.text()
                );
            }
        }
    }
    let shown = state.db.with_conn(|conn| {
        if !requests::show(&state.sync, conn, &synced)? {
            requests::forget(conn, &synced.id)?;
        }
        Ok(())
    });
    if let Err(e) = shown {
        return failed(e);
    }
    state.sync.nudge();
    match shown_answer(state, &synced) {
        Ok(answer) => answer,
        Err(e) => failed(e),
    }
}

fn problem_with(path: &str, body: &Value) -> Option<&'static str> {
    let empty = |key: &str| body[key].as_str().is_none_or(|text| text.trim().is_empty());
    let no_files = body["attachments"].as_array().is_none_or(Vec::is_empty);
    (path.ends_with("/send") && empty("content") && no_files)
        .then_some("content or attachments is required")
}

/// why: `None` means the home is already busy with it, so its answer arrives with the next sync.
async fn act_now(
    state: &ServerState,
    link: &Link,
    synced: &Synced,
) -> Result<Option<Response>, LinkError> {
    let mut names = BTreeSet::new();
    files::named_in(&synced.body.to_string(), &mut names);
    files::send(state, link, names).await?;
    let journal = state.sync.journal().map_err(LinkError::Refused)?;
    let caller = caller(state, &journal).map_err(LinkError::Refused)?;
    let outcome = link.run(caller, synced.clone()).await?;
    if outcome.state == OutcomeState::Running {
        return Ok(None);
    }
    let status = outcome
        .status
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::OK);
    if status.is_success() && outcome.body.is_null() {
        return shown_answer(state, synced)
            .map(Some)
            .map_err(LinkError::Refused);
    }
    Ok(Some((status, Json(outcome.body)).into_response()))
}

fn shown_answer(state: &ServerState, synced: &Synced) -> Result<Response, String> {
    let missing = || refuse(StatusCode::NOT_FOUND, "It is no longer here.");
    let Some((subject, id)) = requests::target_of(&synced.method, &synced.path) else {
        return Ok(missing());
    };
    arrivals::announce_subject(state, subject, &id)?;
    Ok(match subject {
        Subject::Task => {
            store::get_task(&state.db, &id)?.map_or_else(missing, |task| Json(task).into_response())
        }
        Subject::Decision => store::get_decision(&state.db, &id)?
            .map_or_else(missing, |decision| Json(decision).into_response()),
        _ => store::get_artifact(&state.db, &id)?.map_or_else(missing, |artifact| {
            Json(json!({ "artifact": artifact, "file_synced": false, "file_sync_error": null }))
                .into_response()
        }),
    })
}

fn asked_at_hub(state: &ServerState, path: &str) -> Option<Link> {
    let (kind, id) = ["permissions", "approvals"].into_iter().find_map(|kind| {
        path.strip_prefix(&format!("/api/{kind}/"))?
            .strip_suffix("/respond")
            .map(|id| (kind, id))
    })?;
    let there = {
        let asks = hold(&state.sync.asks);
        match kind {
            "permissions" => asks.permissions.iter().any(|p| p.id == id),
            _ => asks.approvals.iter().any(|a| a.id == id),
        }
    };
    there.then(|| state.sync.link()).flatten()
}

async fn with_asks_from_hub(state: &ServerState, path: &str, response: Response) -> Response {
    let asks = hold(&state.sync.asks).clone();
    let extra = match path {
        "/api/permissions" => serde_json::to_value(asks.permissions),
        _ => serde_json::to_value(asks.approvals),
    };
    let Ok(Value::Array(extra)) = extra else {
        return response;
    };
    if extra.is_empty() || !response.status().is_success() {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_BODY_BYTES).await else {
        return refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The list could not be read.",
        );
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(mut list)) => {
            list.extend(extra);
            Json(list).into_response()
        }
        _ => Response::from_parts(parts, Body::from(bytes)),
    }
}

const PASSED_HEADERS: [header::HeaderName; 5] = [
    header::CONTENT_TYPE,
    header::ACCEPT,
    header::RANGE,
    header::IF_NONE_MATCH,
    header::IF_RANGE,
];
const RETURNED_HEADERS: [header::HeaderName; 10] = [
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::CONTENT_DISPOSITION,
    header::CONTENT_SECURITY_POLICY,
    header::ACCEPT_RANGES,
    header::CACHE_CONTROL,
    header::ETAG,
    header::X_CONTENT_TYPE_OPTIONS,
    header::REFERRER_POLICY,
];

fn copied(from: &HeaderMap, names: &[header::HeaderName]) -> HeaderMap {
    names
        .iter()
        .filter_map(|name| Some((name.clone(), from.get(name)?.clone())))
        .collect()
}

/// why: this Mac's own token may be in the address of a picture or preview, and must not leave it.
fn without_tokens(path: &str, query: Option<&str>) -> String {
    let kept: Vec<&str> = query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or_default();
            !key.is_empty() && key != "pt" && !key.to_ascii_lowercase().contains("token")
        })
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

async fn pass_on(link: &Link, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let target = without_tokens(parts.uri.path(), parts.uri.query());
    let sent = link
        .request(parts.method, &target)
        .headers(copied(&parts.headers, &PASSED_HEADERS))
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;
    let answer = match sent {
        Ok(answer) => answer,
        Err(_) => {
            return refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "The Mac this thread runs on can't be reached right now.",
            )
        }
    };
    if answer.status() == StatusCode::UNAUTHORIZED {
        return refuse(StatusCode::BAD_GATEWAY, "The hub did not accept the token.");
    }
    let (status, headers) = (answer.status(), copied(answer.headers(), &RETURNED_HEADERS));
    (status, headers, Body::from_stream(answer.bytes_stream())).into_response()
}
