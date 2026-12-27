use super::arrivals::finish_joining;
use super::catalog::CATALOG;
use super::member::{PAGE_BYTES, PAGE_ROWS};
use super::wire::{
    Asks, Caller, MachineSeen, PullAsk, PullReply, PushAsk, PushReply, RunAsk, FILES_ROUTE,
    PULL_ROUTE, PUSH_ROUTE, RUN_ROUTE,
};
use super::{arrived, files, hold, link::LONG_POLL, only_the_window, refuse, requests};
use crate::app::{AppState, AuthContext};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::Utc;
use roger_sync::{Applied, Audience, Journal};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const LOOK_EVERY: Duration = Duration::from_millis(250);
const MAX_PUSH_BYTES: usize = 64 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(PULL_ROUTE, post(pull))
        .route(PUSH_ROUTE, post(push))
        .route(RUN_ROUTE, post(run))
        .route(
            &format!("{FILES_ROUTE}/{{name}}"),
            get(send_file).put(take_file),
        )
        .layer(DefaultBodyLimit::max(
            files::MAX_FILE_BYTES.max(MAX_PUSH_BYTES),
        ))
}

fn welcome(
    state: &AppState,
    auth: &AuthContext,
    caller: &Caller,
) -> Result<Arc<Journal>, Response> {
    only_the_window(auth)?;
    if !state.hub_identity.hub {
        return Err(refuse(StatusCode::CONFLICT, "That Roger is not a hub."));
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

async fn asks_here(state: &AppState) -> Asks {
    Asks {
        permissions: state.acp_manager.list_pending_permissions().await,
        approvals: state.approval_gate.list_pending().await,
    }
}

async fn pull(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<PullAsk>,
) -> Response {
    let journal = match welcome(&state, &auth, &ask.caller) {
        Ok(journal) => journal,
        Err(refused) => return refused,
    };
    let until = Instant::now() + LONG_POLL;
    let (page, asks) = loop {
        let page = state.db.with_conn(|conn| {
            let latest = journal.latest(conn).map_err(|e| e.to_string())?;
            // why: a position ahead of ours means this hub was restored from an older backup.
            let since = if ask.since > latest { 0 } else { ask.since };
            journal
                .changes_since(
                    conn,
                    Audience::Machine(&ask.caller.machine),
                    since,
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
        let news =
            !page.changes.is_empty() || page.more || page.restart || asks.mark() != ask.asks_seen;
        if news || !ask.wait || Instant::now() >= until {
            break (page, asks);
        }
        tokio::time::sleep(LOOK_EVERY).await;
    };
    let mut machines: Vec<MachineSeen> = hold(&state.sync.seen).values().cloned().collect();
    machines.push(MachineSeen {
        id: journal.machine().to_string(),
        name: state.hub_identity.name.clone(),
        last_seen_at: Some(Utc::now().to_rfc3339()),
        this: false,
    });
    Json(PullReply {
        hub: journal.machine().to_string(),
        hub_name: state.hub_identity.name.clone(),
        page,
        asks_mark: asks.mark(),
        asks,
        machines,
    })
    .into_response()
}

async fn push(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<PushAsk>,
) -> Response {
    let journal = match welcome(&state, &auth, &ask.caller) {
        Ok(journal) => journal,
        Err(refused) => return refused,
    };
    let _step = state.sync.exchanging.lock().await;
    let accepted = state.db.with_conn(|conn| {
        journal
            .in_transaction(conn, || {
                let refusals =
                    journal.accept(conn, &ask.caller.machine, ask.pulled, &ask.changes)?;
                finish_joining(conn)?;
                Ok(refusals)
            })
            .map_err(|e| e.to_string())
    });
    let refusals = match accepted {
        Ok(refusals) => refusals,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let applied = Applied {
        changes: ask
            .changes
            .into_iter()
            .filter(|c| !refusals.iter().any(|r| r.table == c.table && r.id == c.id))
            .collect(),
        kept: Vec::new(),
    };
    let after = state.clone();
    tokio::spawn(async move {
        if let Err(e) = arrived(&after, &applied).await {
            eprintln!("[sync] could not finish changes from another Mac: {e}");
        }
    });
    Json(PushReply { refusals }).into_response()
}

/// why: finished even if the caller goes away, so its answer is there when it asks again.
async fn run(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<RunAsk>,
) -> Response {
    if let Err(refused) = welcome(&state, &auth, &ask.caller) {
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
    let work = tokio::spawn(async move { requests::run_checked(&state, &ask.request).await });
    match work.await {
        Ok(Ok(outcome)) => Json(outcome).into_response(),
        Ok(Err(e)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("it stopped: {e}"),
        ),
    }
}

async fn send_file(
    State(state): State<AppState>,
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
    State(state): State<AppState>,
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
