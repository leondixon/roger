use super::arrivals::{finish_joining, Arrivals};
use super::catalog::CATALOG;
use super::member::{PAGE_BYTES, PAGE_ROWS};
use super::wire::{
    Asks, Caller, MachineSeen, Marks, OutcomeState, PullAsk, PullReply, PushAsk, PushReply,
    RepoUpdatedAsk, RunAsk, FILES_ROUTE, PULL_ROUTE, PUSH_ROUTE, REPO_UPDATED_ROUTE, RUN_ROUTE,
    START_ROUTE,
};
use super::{arrived, files, hold, link::LONG_POLL, only_the_window, refuse, requests, start};
use crate::app::{ServerState, AuthContext};
use crate::app::MemberDevice;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::Utc;
use roger_sync::{Accepted, Applied, Audience, Journal, Mark, Page};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const LOOK_EVERY: Duration = Duration::from_millis(250);
const MAX_PUSH_BYTES: usize = 64 * 1024 * 1024;

pub fn router() -> Router<ServerState> {
    Router::new()
        .route(PULL_ROUTE, post(pull))
        .route(PUSH_ROUTE, post(push))
        .route(RUN_ROUTE, post(run))
        .route(START_ROUTE, post(start::take))
        .route(REPO_UPDATED_ROUTE, post(repo_updated))
        .route(
            &format!("{FILES_ROUTE}/{{name}}"),
            get(send_file).put(take_file),
        )
        .layer(DefaultBodyLimit::max(
            files::MAX_FILE_BYTES.max(MAX_PUSH_BYTES),
        ))
}

pub(crate) fn welcome(
    state: &ServerState,
    auth: &AuthContext,
    member: Option<&MemberDevice>,
    caller: &Caller,
) -> Result<Arc<Journal>, Response> {
    only_the_window(auth)?;
    if !state.hub_identity.hub {
        return Err(refuse(StatusCode::CONFLICT, "That Roger is not a hub."));
    }
    if member.is_some_and(|member| member.machine != caller.machine) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "This Mac's pairing belongs to another Mac. Pair it again.",
        ));
    }
    let failed = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    let journal = state.sync.journal().map_err(failed)?;
    if caller.machine.is_empty() || caller.machine == journal.machine() {
        return Err(refuse(
            StatusCode::CONFLICT,
            "This Mac has the same identity as the hub.",
        ));
    }
    let schema = state
        .db
        .with_conn(|conn| CATALOG.fingerprint(conn).map_err(|e| e.to_string()))
        .map_err(failed)?;
    if caller.schema != schema {
        return Err(refuse(
            StatusCode::UPGRADE_REQUIRED,
            format!(
                "{} and {} run different versions of Roger. Update the older one.",
                caller.name, state.hub_identity.name
            ),
        ));
    }
    hold(&state.sync.seen).insert(
        caller.machine.clone(),
        MachineSeen {
            id: caller.machine.clone(),
            name: caller.name.clone(),
            last_seen_at: Some(Utc::now().to_rfc3339()),
            this: false,
        },
    );
    Ok(journal)
}

async fn asks_here(state: &ServerState) -> Asks {
    Asks {
        permissions: state.acp_manager.list_pending_permissions().await,
        approvals: state.approval_gate.list_pending().await,
    }
}

/// why: a Mac that heard something this database has no record of has outlived a restore.
fn keeps_up(
    state: &ServerState,
    journal: &Journal,
    caller: &Caller,
    marks: &Marks,
    since: i64,
) -> Result<bool, String> {
    state.db.with_conn(|conn| {
        let known = |kind, mark: &str, needed: bool| {
            if mark.is_empty() {
                return Ok(!needed);
            }
            journal
                .knows_mark(conn, &caller.machine, kind, mark)
                .map_err(|e| e.to_string())
        };
        Ok(known(Mark::Pull, &marks.pull, since > 0)? && known(Mark::Push, &marks.push, false)?)
    })
}

async fn pull(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
    Json(ask): Json<PullAsk>,
) -> Response {
    let journal = match welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        Ok(journal) => journal,
        Err(refused) => return refused,
    };
    match keeps_up(&state, &journal, &ask.caller, &ask.marks, ask.since) {
        Ok(true) => {}
        Ok(false) => {
            return Json(PullReply {
                lost_track: true,
                mark: String::new(),
                hub: journal.machine().to_string(),
                hub_name: state.hub_identity.name.clone(),
                page: Page::default(),
                asks: Asks::default(),
                asks_mark: String::new(),
                machines: Vec::new(),
                repo_updates_seq: 0,
                repo_updates: Vec::new(),
            })
            .into_response()
        }
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let until = Instant::now() + LONG_POLL;
    let (page, asks, repo_updates_seq, repo_updates) = loop {
        let notified = state.sync.repo_update_notify.notified();
        let page = state.db.with_conn(|conn| {
            journal
                .changes_since(
                    conn,
                    Audience::Machine(&ask.caller.machine),
                    ask.since,
                    PAGE_ROWS,
                    PAGE_BYTES,
                )
                .map_err(|e| e.to_string())
        });
        let page = match page {
            Ok(page) => page,
            Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        let asks = asks_here(&state).await;
        let (repo_updates_seq, repo_updates) = state
            .sync
            .repo_updates_since(ask.repo_updates_since, &ask.caller.machine);
        let news = !page.changes.is_empty()
            || page.more
            || page.restart
            || asks.mark() != ask.asks_seen
            || !repo_updates.is_empty();
        if news || !ask.wait || state.sync.is_closing() || Instant::now() >= until {
            break (page, asks, repo_updates_seq, repo_updates);
        }
        tokio::select! {
            () = tokio::time::sleep(LOOK_EVERY) => {}
            () = notified => {}
        }
    };
    let mark = match state.db.with_conn(|conn| {
        journal
            .issue_mark(conn, &ask.caller.machine, Mark::Pull)
            .map_err(|e| e.to_string())
    }) {
        Ok(mark) => mark,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut machines: Vec<MachineSeen> = hold(&state.sync.seen).values().cloned().collect();
    machines.push(MachineSeen {
        id: journal.machine().to_string(),
        name: state.hub_identity.name.clone(),
        last_seen_at: Some(Utc::now().to_rfc3339()),
        this: false,
    });
    Json(PullReply {
        lost_track: false,
        mark,
        hub: journal.machine().to_string(),
        hub_name: state.hub_identity.name.clone(),
        page,
        asks_mark: asks.mark(),
        asks,
        machines,
        repo_updates_seq,
        repo_updates,
    })
    .into_response()
}

async fn push(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
    Json(ask): Json<PushAsk>,
) -> Response {
    let journal = match welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        Ok(journal) => journal,
        Err(refused) => return refused,
    };
    let _step = state.sync.exchanging.lock().await;
    match keeps_up(&state, &journal, &ask.caller, &ask.marks, ask.pulled) {
        Ok(true) => {}
        Ok(false) => {
            return Json(PushReply {
                lost_track: true,
                ..PushReply::default()
            })
            .into_response()
        }
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let accepted = state.db.with_conn(|conn| {
        journal
            .in_transaction(conn, || {
                let accepted = journal.accept(
                    conn,
                    &ask.caller.machine,
                    ask.pulled,
                    &ask.changes,
                    &Arrivals,
                )?;
                let mark = journal.issue_mark(conn, &ask.caller.machine, Mark::Push)?;
                finish_joining(conn, false)?;
                Ok((accepted, mark))
            })
            .map_err(|e| e.to_string())
    });
    let (Accepted { refusals, kept }, mark) = match accepted {
        Ok(accepted) => accepted,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let applied = Applied {
        changes: ask
            .changes
            .into_iter()
            .filter(|c| {
                !refusals.iter().any(|r| r.table == c.table && r.id == c.id)
                    && !kept.iter().any(|k| k.table == c.table && k.id == c.id)
            })
            .collect(),
        kept,
    };
    let after = state.clone();
    tokio::spawn(async move {
        if let Err(e) = arrived(&after, &applied).await {
            eprintln!("[sync] could not finish changes from another Mac: {e}");
        }
    });
    Json(PushReply {
        lost_track: false,
        mark,
        refusals,
    })
    .into_response()
}

/// why: finished even if the caller goes away, so its answer is there when it asks again.
async fn run(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
    Json(ask): Json<RunAsk>,
) -> Response {
    if let Err(refused) = welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        return refused;
    }
    if ask.request.from != ask.caller.machine
        || requests::target_of(&ask.request.method, &ask.request.path).is_none()
    {
        return refuse(
            StatusCode::BAD_REQUEST,
            "That can't be done from another Mac.",
        );
    }
    let later = state.clone();
    let work = tokio::spawn(async move { requests::run_checked(&state, &ask.request).await });
    match work.await {
        Ok(Ok(outcome)) => {
            if outcome.state == OutcomeState::Failed {
                tokio::spawn(async move {
                    tokio::time::sleep(requests::ANSWER_LOST_AFTER + LOOK_EVERY).await;
                    if let Err(e) = requests::run_waiting(&later).await {
                        eprintln!("[sync] could not check for lost answers: {e}");
                    }
                });
            }
            Json(outcome).into_response()
        }
        Ok(Err(e)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("it stopped: {e}"),
        ),
    }
}

async fn repo_updated(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
    Json(ask): Json<RepoUpdatedAsk>,
) -> Response {
    if let Err(refused) = welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        return refused;
    }
    let project_id = ask.project_id.trim().to_string();
    let base_branch = ask.base_branch.trim().to_string();
    if project_id.is_empty() || base_branch.is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "Missing project or branch.");
    }
    let seq = state
        .sync
        .record_repo_updated(&project_id, &base_branch, &ask.caller.machine);
    let hub_state = state.clone();
    tokio::spawn(async move {
        let has_local_dir = hub_state
            .db
            .get_project(&project_id)
            .ok()
            .flatten()
            .is_some_and(|p| {
                let path = p.path.trim();
                !path.is_empty() && std::path::Path::new(path).is_dir()
            });
        if !has_local_dir {
            return;
        }
        if let Err(err) = crate::coordination::orchestrator::origin_sync::sync_project_origin_for_branch(
            &hub_state,
            &project_id,
            Some(&base_branch),
        )
        .await
        {
            eprintln!("[sync] hub origin sync for {project_id} failed: {err}");
        }
    });
    Json(serde_json::json!({ "ok": true, "seq": seq })).into_response()
}

async fn send_file(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Path(name): Path<String>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    let Some(path) = files::path_of(&state, &name) else {
        return refuse(StatusCode::BAD_REQUEST, "That file name is not allowed.");
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => bytes.into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            refuse(StatusCode::NOT_FOUND, "No such file.")
        }
        Err(e) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("read the file: {e}"),
        ),
    }
}

async fn take_file(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Path(name): Path<String>,
    bytes: Bytes,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match files::save(&state, &name, &bytes).await {
        Ok(()) => Json(serde_json::json!({ "saved": true })).into_response(),
        Err(e) => refuse(StatusCode::BAD_REQUEST, e),
    }
}
