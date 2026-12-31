use super::catalog::Subject;
use super::clashes::{self, Step};
use super::wire::{Outcome, OutcomeState, Request, REQUEST_HEADER};
use super::SyncService;
use crate::app::{ServerState, AuthContext};
use crate::coordination::orchestrator::home::away_home;
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request as HttpRequest};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

/// why: longer than a request may wait unasked, so nothing is ever run a second time.
pub const RESULTS_KEPT_DAYS: i64 = 60;
const ASK_AFTER_DAYS: i64 = 30;
/// why: the other Mac gives up on an answer well before this, and then says it is still waiting.
pub const ANSWER_LOST_AFTER: Duration = Duration::from_secs(60);
const HELD_FOR_CALLER: &str = "\"live\"";

const MAX_ANSWER_BYTES: usize = 32 * 1024 * 1024;

/// why: too late, these would hit a later turn or merge than the one the person meant.
const SOON_OVER_AFTER: chrono::Duration = chrono::Duration::minutes(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Cancel,
    Stop,
    CancelMerge,
    Delete,
}

impl Ending {
    pub fn of(method: &str, path: &str) -> Option<(Self, String)> {
        let rest = path.strip_prefix("/api/orchestrator/tasks/")?;
        let parts: Vec<&str> = rest.split('/').collect();
        let (ending, id) = match (method, parts.as_slice()) {
            ("POST", [id, "cancel"]) => (Self::Cancel, id),
            ("POST", [id, "stop"]) => (Self::Stop, id),
            ("DELETE", [id, "merge"]) => (Self::CancelMerge, id),
            ("DELETE", [id]) => (Self::Delete, id),
            _ => return None,
        };
        (!id.is_empty()).then(|| (ending, (*id).to_string()))
    }

    pub fn route(self, id: &str) -> (Method, String) {
        let task = format!("/api/orchestrator/tasks/{id}");
        match self {
            Self::Cancel => (Method::POST, format!("{task}/cancel")),
            Self::Stop => (Method::POST, format!("{task}/stop")),
            Self::CancelMerge => (Method::DELETE, format!("{task}/merge")),
            Self::Delete => (Method::DELETE, task),
        }
    }

    pub fn what(self) -> &'static str {
        match self {
            Self::Cancel => "cancel this thread",
            Self::Stop => "stop this thread",
            Self::CancelMerge => "cancel the merge",
            Self::Delete => "delete this thread",
        }
    }

    fn is_soon_over(self) -> bool {
        matches!(self, Self::Stop | Self::CancelMerge)
    }
}

/// why: only these can wait for a thread's home; anything else needs its files or its running agent.
pub fn target_of(method: &str, path: &str) -> Option<(Subject, String)> {
    if let Some((_, id)) = Ending::of(method, path) {
        return Some((Subject::Task, id));
    }
    let rest = path.strip_prefix("/api/orchestrator/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let (subject, id) = match (method, parts.as_slice()) {
        ("POST", ["tasks", id, "send"]) => (Subject::Task, id),
        ("POST", ["decisions", id, "resolve" | "dismiss"]) => (Subject::Decision, id),
        ("PATCH", ["artifacts", id]) => (Subject::Artifact, id),
        _ => return None,
    };
    Some((subject, (*id).to_string()))
}

pub fn new_request(
    state: &ServerState,
    task_id: &str,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Request, String> {
    let seen = match target_of(method, path) {
        Some((Subject::Artifact, id)) => {
            crate::coordination::orchestrator::store::get_artifact(&state.db, &id)?
                .map(|a| json!({ "content": a.content, "version": a.version }))
                .unwrap_or_default()
        }
        _ => Value::Null,
    };
    Ok(Request {
        id: format!("sreq_{}", Uuid::new_v4()),
        from: state.sync.machine().to_string(),
        task_id: task_id.to_string(),
        method: method.to_string(),
        path: path.to_string(),
        body,
        seen,
        created_at: Utc::now().to_rfc3339(),
    })
}

pub fn remember(conn: &Connection, request: &Request) -> Result<(), String> {
    conn.execute(
        "INSERT INTO sync_requests(id,task_id,method,path,body_json,seen_json,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            request.id,
            request.task_id,
            request.method,
            request.path,
            request.body.to_string(),
            request.seen.to_string(),
            request.created_at
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("save the waiting change: {e}"))
}

pub fn forget(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM sync_requests WHERE id=?1", [id])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// why: what the person did shows at once on this Mac, without counting as a change made here.
pub fn show(sync: &SyncService, conn: &Connection, request: &Request) -> Result<bool, String> {
    let Some((subject, id)) = target_of(&request.method, &request.path) else {
        return Ok(true);
    };
    // why: the home's answer can overtake a lost reply, and must not be covered up again.
    if outcome_of(conn, &request.id)?.is_some_and(|o| o.state != OutcomeState::Running) {
        return Ok(false);
    }
    let journal = sync.journal()?;
    if let Some((ending, id)) = Ending::of(&request.method, &request.path) {
        let home = away_home(conn, &id)?.map_or_else(|| "its machine".to_string(), |h| h.name);
        let activity = format!("Waiting for {home} to {}", ending.what());
        return journal
            .without_recording(conn, || {
                conn.execute(
                    "UPDATE orch_tasks SET current_activity=?2 WHERE id=?1",
                    [&id, &activity],
                )?;
                Ok(true)
            })
            .map_err(|e| e.to_string());
    }
    journal
        .without_recording(conn, || {
            match subject {
                Subject::Task => {
                    let shown = format!("oqm_{}", request.id);
                    let attachments = match &request.body["attachments"] {
                        Value::Array(items) => Value::Array(items.clone()),
                        _ => json!([]),
                    };
                    conn.execute(
                        "INSERT INTO orch_queued_messages(id,task_id,content,attachments_json,created_at,updated_at)
                         VALUES(?1,?2,?3,?4,?5,?5)",
                        params![
                            shown,
                            id,
                            request.body["content"].as_str().unwrap_or_default(),
                            attachments.to_string(),
                            request.created_at
                        ],
                    )?;
                    conn.execute(
                        "UPDATE sync_requests SET shown_json=?2 WHERE id=?1",
                        params![request.id, json!(shown).to_string()],
                    )?;
                }
                Subject::Decision => {
                    let answer = clashes::answer_text(conn, &id, &request.body)
                        .map_err(roger_sync::SyncError::Domain)?;
                    let dismissed = request.path.ends_with("/dismiss");
                    conn.execute(
                        "UPDATE orch_decisions SET status=?2, answer=?3, resolved_at=?4 WHERE id=?1",
                        params![
                            id,
                            if dismissed { "dismissed" } else { "resolved" },
                            answer,
                            request.created_at
                        ],
                    )?;
                }
                Subject::Artifact => {
                    conn.execute(
                        "UPDATE orch_artifacts SET title=COALESCE(?2,title), content=COALESCE(?3,content),
                            edited_by_user=1, updated_at=?4 WHERE id=?1",
                        params![
                            id,
                            request.body["title"].as_str(),
                            request.body["content"].as_str(),
                            request.created_at
                        ],
                    )?;
                }
                Subject::Annotation | Subject::PlanReply => {}
            }
            Ok(true)
        })
        .map_err(|e| e.to_string())
}

/// why: the home's own rows replace what was shown here once it has dealt with the request.
pub fn clear_answered(sync: &SyncService, conn: &Connection) -> Result<Vec<String>, String> {
    let journal = sync.journal()?;
    forget_endings_of_gone_threads(conn)?;
    let answered: Vec<(String, String, Option<String>)> = conn
        .prepare(
            "SELECT q.id, q.task_id, q.shown_json FROM sync_requests q
             JOIN sync_request_results r ON r.id=q.id
             WHERE q.home_machine_id IS NULL AND r.home_machine_id IS NOT NULL
               AND (r.state IN ('done','clash') OR (r.state='failed' AND r.told=1))",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    for (id, task_id, shown) in answered {
        if let Some(shown) = shown.and_then(|s| serde_json::from_str::<String>(&s).ok()) {
            journal
                .without_recording(conn, || {
                    conn.execute("DELETE FROM orch_queued_messages WHERE id=?1", [&shown])?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
        }
        forget(conn, &id)?;
        tasks.push(task_id);
    }
    Ok(tasks)
}

fn forget_endings_of_gone_threads(conn: &Connection) -> Result<(), String> {
    let orphans = conn
        .prepare(
            "SELECT id,home_machine_id,task_id,method,path,body_json,seen_json,created_at
             FROM sync_requests q WHERE home_machine_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM orch_tasks t WHERE t.id=q.task_id)",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], row_to_request)?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| e.to_string())?;
    for request in orphans {
        if Ending::of(&request.method, &request.path).is_some() {
            forget(conn, &request.id)?;
        }
    }
    Ok(())
}

/// why: pressing the button again while the home is away must not line the same thing up twice.
pub fn waiting_already(conn: &Connection, method: &str, path: &str) -> Result<bool, String> {
    let since = (Utc::now() - SOON_OVER_AFTER).to_rfc3339();
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_requests q WHERE q.method=?1 AND q.path=?2
            AND q.home_machine_id IS NULL AND q.created_at>?3
            AND NOT EXISTS(SELECT 1 FROM sync_request_results r WHERE r.id=q.id))",
        [method, path, &since],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// why: a thread its home has deleted is kept only for changes, never for a wish to end it.
pub fn holds_changes_for(conn: &Connection, task_id: &str) -> rusqlite::Result<bool> {
    let waiting: Vec<(String, String)> = conn
        .prepare(
            "SELECT q.method,q.path FROM sync_requests q WHERE q.task_id=?1
                AND q.home_machine_id IS NULL AND NOT EXISTS(
                    SELECT 1 FROM sync_request_results r WHERE r.id=q.id AND r.state<>'gone')",
        )?
        .query_map([task_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let endings: Vec<Option<Ending>> = waiting
        .iter()
        .map(|(method, path)| Ending::of(method, path).map(|(ending, _)| ending))
        .collect();
    Ok(endings.contains(&None) && !endings.contains(&Some(Ending::Delete)))
}

fn row_to_request(r: &rusqlite::Row<'_>) -> rusqlite::Result<Request> {
    let json = |index: usize| -> rusqlite::Result<Value> {
        let text: String = r.get(index)?;
        Ok(serde_json::from_str(&text).unwrap_or_default())
    };
    Ok(Request {
        id: r.get(0)?,
        from: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        task_id: r.get(2)?,
        method: r.get(3)?,
        path: r.get(4)?,
        body: json(5)?,
        seen: json(6)?,
        created_at: r.get(7)?,
    })
}

pub fn made_here_for(conn: &Connection, task_id: &str) -> Result<Vec<Request>, String> {
    conn.prepare(
        "SELECT id,home_machine_id,task_id,method,path,body_json,seen_json,created_at
         FROM sync_requests WHERE task_id=?1 AND home_machine_id IS NULL ORDER BY created_at, id",
    )
    .and_then(|mut stmt| stmt.query_map([task_id], row_to_request)?.collect())
    .map_err(|e| e.to_string())
}

/// why: threads that live here, or that no longer exist anywhere the hub knows of.
fn waiting_for_us(conn: &Connection, is_hub: bool) -> Result<Vec<Request>, String> {
    conn.prepare(
        "SELECT q.id,q.home_machine_id,q.task_id,q.method,q.path,q.body_json,q.seen_json,q.created_at
         FROM sync_requests q LEFT JOIN orch_tasks t ON t.id=q.task_id
         WHERE NOT EXISTS(SELECT 1 FROM sync_request_results r WHERE r.id=q.id)
           AND ((t.id IS NOT NULL AND t.home_machine_id IS NULL) OR (t.id IS NULL AND ?1))
         ORDER BY q.created_at, q.id",
    )
    .and_then(|mut stmt| stmt.query_map([is_hub], row_to_request)?.collect())
    .map_err(|e| e.to_string())
}

pub async fn run_waiting(state: &ServerState) -> Result<(), String> {
    let _one = state.sync.running_requests.lock().await;
    let is_hub = state.hub_identity.hub;
    let (waiting, untold) = state
        .db
        .with_conn(|conn| Ok((waiting_for_us(conn, is_hub)?, untold_refusals(conn)?)))?;
    // why: one that cannot be done must not hold up the rest.
    for request in waiting {
        if let Some(refused) = misdirected(state, &request)? {
            eprintln!("[sync] refused {} {}", request.method, request.path);
            state.db.with_conn(|conn| {
                finish(conn, &request, &refused)?;
                tell(conn, &request.id)
            })?;
            continue;
        }
        if let Err(e) = run(state, &request, false).await {
            eprintln!("[sync] could not do {}: {e}", request.id);
        }
    }
    for (request, reason) in untold {
        clashes::not_done(state, &request, &reason).await?;
        state.db.with_conn(|conn| tell(conn, &request.id))?;
    }
    Ok(())
}

/// why: refused while the person waited, but that answer was lost, so only a card can say so now.
fn untold_refusals(conn: &Connection) -> Result<Vec<(Request, String)>, String> {
    let lost_before = (Utc::now() - ANSWER_LOST_AFTER).to_rfc3339();
    conn.prepare(
        "SELECT q.id,q.home_machine_id,q.task_id,q.method,q.path,q.body_json,q.seen_json,q.created_at,
                r.body_json
         FROM sync_requests q JOIN sync_request_results r ON r.id=q.id
         JOIN orch_tasks t ON t.id=q.task_id AND t.home_machine_id IS NULL
         WHERE r.home_machine_id IS NULL AND r.state='failed' AND r.told=0
           AND r.finished_at<?1",
    )
    .and_then(|mut stmt| {
        stmt.query_map([lost_before], |r| {
            let body: Option<String> = r.get(8)?;
            let body: Value = body
                .and_then(|b| serde_json::from_str(&b).ok())
                .unwrap_or_default();
            let reason = body["error"].as_str().unwrap_or("It was refused.");
            Ok((row_to_request(r)?, reason.to_string()))
        })?
        .collect()
    })
    .map_err(|e| e.to_string())
}

fn tell(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("UPDATE sync_request_results SET told=1 WHERE id=?1", [id])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn outcome_of(conn: &Connection, id: &str) -> Result<Option<Outcome>, String> {
    conn.query_row(
        "SELECT state,status,body_json FROM sync_request_results WHERE id=?1",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<u16>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        },
    )
    .optional()
    .map_err(|e| e.to_string())?
    .map(|(state, status, body)| {
        Ok(Outcome {
            state: serde_json::from_value(Value::String(state)).map_err(|e| e.to_string())?,
            status,
            body: body
                .and_then(|b| serde_json::from_str(&b).ok())
                .unwrap_or_default(),
        })
    })
    .transpose()
}

/// why: written before anything happens, so a repeated or interrupted request never runs twice.
/// The request is kept beside it, so after a crash there is something to ask the person about.
pub fn claim(sync: &SyncService, conn: &Connection, request: &Request) -> Result<bool, String> {
    let journal = sync.journal()?;
    journal
        .in_transaction(conn, || {
            let added = conn.execute(
                "INSERT OR IGNORE INTO sync_request_results(id,task_id,state,finished_at)
                 VALUES(?1,?2,'running',?3)",
                params![request.id, request.task_id, Utc::now().to_rfc3339()],
            )?;
            if added == 1 && request.from != sync.machine() {
                journal.without_recording(conn, || {
                    conn.execute(
                        "INSERT OR IGNORE INTO sync_requests(id,home_machine_id,task_id,method,path,
                            body_json,seen_json,shown_json,created_at)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                        params![
                            request.id,
                            request.from,
                            request.task_id,
                            request.method,
                            request.path,
                            request.body.to_string(),
                            request.seen.to_string(),
                            HELD_FOR_CALLER,
                            request.created_at
                        ],
                    )?;
                    Ok(())
                })?;
            }
            Ok(added == 1)
        })
        .map_err(|e| e.to_string())
}

fn drop_held(sync: &SyncService, conn: &Connection, id: &str) -> Result<(), String> {
    sync.journal()?
        .without_recording(conn, || {
            conn.execute(
                "DELETE FROM sync_requests WHERE id=?1 AND shown_json=?2 AND NOT EXISTS(
                    SELECT 1 FROM sync_rows WHERE tbl='sync_requests' AND row_id=?1 AND deleted=0)",
                [id, HELD_FOR_CALLER],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

/// why: nothing happened yet, so it is safe and necessary to be able to try again.
pub fn release_claim(sync: &SyncService, conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM sync_request_results WHERE id=?1 AND home_machine_id IS NULL
            AND state IN ('running','failed')",
        [id],
    )
    .map_err(|e| e.to_string())?;
    drop_held(sync, conn, id)
}

pub fn finish(conn: &Connection, request: &Request, outcome: &Outcome) -> Result<(), String> {
    let state = serde_json::to_value(outcome.state).map_err(|e| e.to_string())?;
    let small = |body: &Value| {
        let text = body.to_string();
        (text.len() <= 64 * 1024).then_some(text)
    };
    conn.execute(
        "INSERT INTO sync_request_results(id,task_id,state,status,body_json,finished_at)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(id) DO UPDATE SET state=excluded.state, status=excluded.status,
            body_json=excluded.body_json, finished_at=excluded.finished_at",
        params![
            request.id,
            request.task_id,
            state.as_str(),
            outcome.status,
            small(&outcome.body),
            Utc::now().to_rfc3339()
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// why: `live` means the person is waiting for this answer, so a plain refusal needs no card.
pub async fn run(state: &ServerState, request: &Request, live: bool) -> Result<Outcome, String> {
    if !state
        .db
        .with_conn(|conn| claim(&state.sync, conn, request))?
    {
        return Ok(state
            .db
            .with_conn(|conn| outcome_of(conn, &request.id))?
            .unwrap_or(Outcome {
                state: OutcomeState::Running,
                status: None,
                body: Value::Null,
            }));
    }
    let outcome = match carry_out(state, request, live).await {
        Ok(outcome) => outcome,
        Err(e) => {
            state
                .db
                .with_conn(|conn| release_claim(&state.sync, conn, &request.id))?;
            return Err(e);
        }
    };
    state.db.with_conn(|conn| {
        let journal = state.sync.journal()?;
        journal
            .in_transaction(conn, || {
                let domain = roger_sync::SyncError::Domain;
                finish(conn, request, &outcome).map_err(domain)?;
                if !live && outcome.state == OutcomeState::Failed {
                    tell(conn, &request.id).map_err(domain)?;
                }
                drop_held(&state.sync, conn, &request.id).map_err(domain)?;
                // why: sent again even when unchanged here, to replace what the other Mac shows meanwhile.
                match target_of(&request.method, &request.path) {
                    Some((Subject::Task, id))
                        if Ending::of(&request.method, &request.path).is_some() =>
                    {
                        journal.republish(conn, Subject::Task.table(), &id)
                    }
                    Some((Subject::Task, _)) | None => Ok(()),
                    Some((subject, id)) => journal.republish(conn, subject.table(), &id),
                }
            })
            .map_err(|e| e.to_string())
    })?;
    state.sync.nudge();
    Ok(outcome)
}

/// why: an error from here means nothing was done; anything the routes answered is an outcome.
async fn carry_out(state: &ServerState, request: &Request, live: bool) -> Result<Outcome, String> {
    let gone = clashes::is_gone(state, request)?;
    let ending = Ending::of(&request.method, &request.path).map(|(ending, _)| ending);
    let missed = ending.is_some_and(Ending::is_soon_over) && is_older(request, SOON_OVER_AFTER);
    if !live && !gone && (missed || is_older(request, chrono::Duration::days(ASK_AFTER_DAYS))) {
        let reason = if missed {
            "It arrived more than 10 minutes late, and the thread may have moved on.".to_string()
        } else {
            format!("It was written more than {ASK_AFTER_DAYS} days ago, so check it first.")
        };
        clashes::not_done(state, request, &reason).await?;
        return Ok(Outcome {
            state: OutcomeState::Failed,
            status: Some(409),
            body: json!({ "error": reason }),
        });
    }
    Ok(match clashes::check(state, request).await? {
        Step::Gone => Outcome {
            state: OutcomeState::Gone,
            status: Some(404),
            body: json!({ "error": "This thread has been deleted." }),
        },
        Step::Already => Outcome {
            state: OutcomeState::Done,
            status: Some(200),
            body: Value::Null,
        },
        Step::Run(body) => {
            let (status, answer) = dispatch(state, request, &body).await?;
            if status < 400 {
                Outcome {
                    state: OutcomeState::Done,
                    status: Some(status),
                    body: answer,
                }
            } else {
                if !live {
                    let reason = answer["error"].as_str().unwrap_or("It was refused.");
                    clashes::not_done(state, request, reason).await?;
                }
                Outcome {
                    state: OutcomeState::Failed,
                    status: Some(status),
                    body: answer,
                }
            }
        }
        Step::Clash(clash) => {
            clashes::raise(state, request, clash).await?;
            Outcome {
                state: OutcomeState::Clash,
                status: Some(409),
                body: json!({ "error": "This changed on another Mac too. Pick a version on the card." }),
            }
        }
    })
}

/// why: after this long the record of an earlier try may be gone, so running it could repeat it.
fn is_older(request: &Request, than: chrono::Duration) -> bool {
    chrono::DateTime::parse_from_rfc3339(&request.created_at).is_ok_and(|at| {
        Utc::now() - at.with_timezone(&Utc) > than
    })
}

/// why: goes through the same routes as the window, so a synced action follows every normal rule.
pub async fn dispatch(
    state: &ServerState,
    request: &Request,
    body: &Value,
) -> Result<(u16, Value), String> {
    let routes = state.sync.routes()?;
    let mut http = HttpRequest::builder()
        .method(request.method.as_str())
        .uri(&request.path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(REQUEST_HEADER, &request.id)
        .body(Body::from(body.to_string()))
        .map_err(|e| format!("rebuild the request: {e}"))?;
    http.extensions_mut().insert(AuthContext::UiClient);
    let response = match routes.oneshot(http).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status().as_u16();
    // why: it has already been done by now, so an answer that cannot be read is not a failure.
    let answer = match to_bytes(response.into_body(), MAX_ANSWER_BYTES).await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Value::Null,
    };
    Ok((status, answer))
}

/// why: Roger stopped part way, so nobody knows whether it happened; asking beats doing it twice.
pub async fn recover_interrupted(state: &ServerState) -> Result<(), String> {
    let interrupted: Vec<Request> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT q.id,q.home_machine_id,q.task_id,q.method,q.path,q.body_json,q.seen_json,q.created_at
             FROM sync_requests q JOIN sync_request_results r ON r.id=q.id
             WHERE r.state='running' AND r.home_machine_id IS NULL",
        )
        .and_then(|mut stmt| stmt.query_map([], row_to_request)?.collect())
        .map_err(|e| e.to_string())
    })?;
    for request in interrupted {
        // why: ending something twice does no harm, so it is simply done again.
        if Ending::of(&request.method, &request.path).is_some() {
            state
                .db
                .with_conn(|conn| release_claim(&state.sync, conn, &request.id))?;
            continue;
        }
        clashes::not_done(
            state,
            &request,
            "Roger stopped while doing this, so it may already have happened. Check the thread first.",
        )
        .await?;
        let outcome = Outcome {
            state: OutcomeState::Failed,
            status: None,
            body: json!({ "error": "Roger stopped while doing this." }),
        };
        state.db.with_conn(|conn| {
            finish(conn, &request, &outcome)?;
            tell(conn, &request.id)?;
            drop_held(&state.sync, conn, &request.id)
        })?;
    }
    Ok(())
}

pub fn prune(conn: &Connection, before: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM sync_request_results WHERE home_machine_id IS NULL AND finished_at<?1
            AND state<>'held' AND NOT EXISTS(SELECT 1 FROM sync_requests q WHERE q.id=sync_request_results.id)",
        [before],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// why: a caller could name any thread beside any path, so both must be the same thread here.
pub async fn run_checked(state: &ServerState, request: &Request) -> Result<Outcome, String> {
    if let Some(refused) = misdirected(state, request)? {
        return Ok(refused);
    }
    run(state, request, true).await
}

fn misdirected(state: &ServerState, request: &Request) -> Result<Option<Outcome>, String> {
    let Some((subject, id)) = target_of(&request.method, &request.path) else {
        return Ok(Some(refusal("That can't be done from another Mac.")));
    };
    state.db.with_conn(|conn| {
        let owner = subject.task_id(conn, &id)?;
        if owner.is_some_and(|owner| owner != request.task_id) {
            return Ok(Some(refusal("That belongs to another thread.")));
        }
        Ok(
            crate::coordination::orchestrator::home::away_home(conn, &request.task_id)?
                .map(|home| refusal(&format!("This thread runs on {}.", home.name))),
        )
    })
}

fn refusal(why: &str) -> Outcome {
    Outcome {
        state: OutcomeState::Failed,
        status: Some(409),
        body: json!({ "error": why }),
    }
}
