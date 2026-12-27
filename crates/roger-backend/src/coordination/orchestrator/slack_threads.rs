//! Slack conversations Roger posted to for the user, watched so replies can be read in-app.
//! Only the UI reaches these: no agent route, snapshot or persisted event carries them.

use super::store::{self, now_rfc3339};
use super::types::compact_single_line;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::app::AppState;
use crate::integrations::slack::{
    created_at_from_ts, is_slack_id, is_slack_ts, slack_ts_key, ConversationKind, SlackFailure,
    SlackMessage, SlackRecipient, SlackThreadMessage,
};
use crate::models::AppSettings;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

const ACTIVE_DAYS: i64 = 14;
const MAX_SUBJECT_CHARS: usize = 120;
const COLS: &str = "id, channel_id, channel_label, channel_kind, thread_ts, task_id, work_key, subject, permalink, last_read_ts, last_added_ts, last_reply_at, unread_count, created_at, updated_at";
const LINK_HELP: &str = "That doesn't look like a Slack message link. In Slack, open the message's menu, choose \"Copy link\" and paste it here.";

#[derive(Debug, Clone, Serialize)]
pub struct SlackThread {
    pub id: String,
    pub channel_id: String,
    pub channel_label: String,
    pub channel_kind: ConversationKind,
    pub thread_ts: String,
    pub task_id: Option<String>,
    pub work_key: Option<String>,
    pub subject: String,
    pub permalink: Option<String>,
    pub last_read_ts: Option<String>,
    pub last_added_ts: Option<String>,
    pub last_reply_at: Option<String>,
    pub unread_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
struct TaskLink {
    task_id: String,
    work_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Sent,
    PastedLink,
}

/// A message that starts, or continues, watching a conversation.
struct Watch {
    source: Source,
    recipient: SlackRecipient,
    root_ts: String,
    read_ts: String,
    subject: String,
    permalink: Option<String>,
    link: Option<TaskLink>,
}

// ============================================================================
// Store
// ============================================================================

fn row_to_thread(row: &Row<'_>) -> rusqlite::Result<SlackThread> {
    let kind: String = row.get(3)?;
    let channel_kind = serde_json::from_value(Value::String(kind)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(SlackThread {
        id: row.get(0)?,
        channel_id: row.get(1)?,
        channel_label: row.get(2)?,
        channel_kind,
        thread_ts: row.get(4)?,
        task_id: row.get(5)?,
        work_key: row.get(6)?,
        subject: row.get(7)?,
        permalink: row.get(8)?,
        last_read_ts: row.get(9)?,
        last_added_ts: row.get(10)?,
        last_reply_at: row.get(11)?,
        unread_count: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn find(conn: &Connection, id: &str) -> Result<Option<SlackThread>, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM slack_threads WHERE id = ?1"),
        params![id],
        row_to_thread,
    )
    .optional()
    .map_err(|e| format!("read slack thread: {e}"))
}

/// The row already watching this conversation: DMs are watched whole, channels per thread.
fn find_conversation(
    conn: &Connection,
    channel_id: &str,
    kind: ConversationKind,
    root_ts: &str,
) -> Result<Option<SlackThread>, String> {
    let filter = if kind.is_direct() {
        "channel_kind IN ('dm', 'group_dm') AND ?2 IS NOT NULL"
    } else {
        "channel_kind NOT IN ('dm', 'group_dm') AND thread_ts = ?2"
    };
    conn.query_row(
        &format!("SELECT {COLS} FROM slack_threads WHERE channel_id = ?1 AND {filter}"),
        params![channel_id, root_ts],
        row_to_thread,
    )
    .optional()
    .map_err(|e| format!("find slack thread: {e}"))
}

fn save(conn: &Connection, t: &SlackThread) -> Result<(), String> {
    conn.execute(
        &format!(
            "INSERT INTO slack_threads ({COLS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                 channel_label = ?3, channel_kind = ?4, thread_ts = ?5, task_id = ?6,
                 work_key = ?7, subject = ?8, permalink = ?9, last_read_ts = ?10,
                 last_added_ts = ?11, last_reply_at = ?12, unread_count = ?13, updated_at = ?15"
        ),
        params![
            t.id,
            t.channel_id,
            t.channel_label,
            t.channel_kind.as_str(),
            t.thread_ts,
            t.task_id,
            t.work_key,
            t.subject,
            t.permalink,
            t.last_read_ts,
            t.last_added_ts,
            t.last_reply_at,
            t.unread_count,
            t.created_at,
            t.updated_at,
        ],
    )
    .map_err(|e| format!("save slack thread: {e}"))?;
    Ok(())
}

fn active_since() -> String {
    (Utc::now() - chrono::Duration::days(ACTIVE_DAYS)).to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn list_active(db: &Database) -> Result<Vec<SlackThread>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {COLS} FROM slack_threads WHERE updated_at >= ?1 ORDER BY updated_at DESC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![active_since()], row_to_thread)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("list slack threads: {e}"));
        rows
    })
}

/// Reads, changes and writes one row under the connection lock, so concurrent calls can't
/// overwrite each other's read state.
fn update(
    db: &Database,
    id: &str,
    change: impl FnOnce(&mut SlackThread),
) -> Result<Option<SlackThread>, String> {
    db.with_conn(|conn| {
        let Some(mut thread) = find(conn, id)? else {
            return Ok(None);
        };
        change(&mut thread);
        save(conn, &thread)?;
        Ok(Some(thread))
    })
}

fn watch(db: &Database, watch: Watch) -> Result<SlackThread, String> {
    db.with_conn(|conn| {
        let now = now_rfc3339();
        let existing = find_conversation(
            conn,
            &watch.recipient.id,
            watch.recipient.kind,
            &watch.root_ts,
        )?;
        let thread = match existing {
            None => SlackThread {
                id: format!("sthr_{}", Uuid::new_v4()),
                channel_id: watch.recipient.id,
                channel_label: watch.recipient.label,
                channel_kind: watch.recipient.kind,
                thread_ts: watch.root_ts,
                task_id: watch.link.as_ref().map(|l| l.task_id.clone()),
                work_key: watch.link.and_then(|l| l.work_key),
                subject: watch.subject,
                permalink: watch.permalink,
                last_read_ts: Some(watch.read_ts),
                last_added_ts: None,
                last_reply_at: None,
                unread_count: 0,
                created_at: now.clone(),
                updated_at: now,
            },
            Some(mut thread) => {
                let lapsed = thread.updated_at < active_since();
                if let Some(link) = watch.link {
                    thread.task_id = Some(link.task_id);
                    thread.work_key = link.work_key;
                }
                if lapsed {
                    thread.thread_ts = watch.root_ts;
                    thread.last_read_ts = Some(watch.read_ts);
                    thread.last_added_ts = None;
                    thread.last_reply_at = None;
                    thread.unread_count = 0;
                    thread.permalink = watch.permalink;
                } else {
                    thread.permalink = thread.permalink.or(watch.permalink);
                }
                if lapsed || watch.source == Source::Sent {
                    thread.channel_label = watch.recipient.label;
                    thread.subject = watch.subject;
                    thread.updated_at = now;
                }
                thread
            }
        };
        save(conn, &thread)?;
        Ok(thread)
    })
}

fn is_later(at: &str, than: &str) -> bool {
    let parse = |value: &str| DateTime::parse_from_rfc3339(value).ok();
    parse(at) > parse(than)
}

/// Moves the read mark forward only, and clears unread once it covers the newest reply seen.
fn advance_read(thread: &mut SlackThread, ts: &str) {
    let read = thread.last_read_ts.as_deref().map(slack_ts_key);
    if read.is_none_or(|read| slack_ts_key(ts) > read) {
        thread.last_read_ts = Some(ts.to_string());
    }
    let read_at = created_at_from_ts(thread.last_read_ts.as_deref().unwrap_or(ts));
    let caught_up = thread
        .last_reply_at
        .as_deref()
        .is_none_or(|reply| !is_later(reply, &read_at));
    if caught_up {
        thread.unread_count = 0;
    }
}

/// Recounts unread against the row's current read mark, which may have moved during the fetch.
fn apply_seen(thread: &mut SlackThread, messages: &[SlackThreadMessage]) {
    let read = thread
        .last_read_ts
        .as_deref()
        .map(slack_ts_key)
        .unwrap_or_default();
    let replies: Vec<&SlackMessage> = messages
        .iter()
        .filter(|m| !m.is_self && m.message.ts != thread.thread_ts)
        .map(|m| &m.message)
        .collect();
    thread.unread_count = replies
        .iter()
        .filter(|m| slack_ts_key(&m.ts) > read)
        .count();
    let Some(newest) = replies.iter().max_by_key(|m| slack_ts_key(&m.ts)) else {
        return;
    };
    let newer = thread
        .last_reply_at
        .as_deref()
        .is_none_or(|seen| is_later(&newest.created_at, seen));
    if newer {
        thread.last_reply_at = Some(newest.created_at.clone());
        if slack_ts_key(&newest.ts) > read {
            thread.updated_at = now_rfc3339();
        }
    }
}

// ============================================================================
// Recording sent messages
// ============================================================================

fn subject_from(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    compact_single_line(line, MAX_SUBJECT_CHARS)
}

/// `None` when there is no such task.
fn task_link(db: &Database, task_id: &str) -> Result<Option<TaskLink>, String> {
    Ok(store::get_task(db, task_id)?.map(|task| TaskLink {
        task_id: task.id,
        work_key: task
            .work_key
            .filter(|key| !key.contains('/'))
            .and_then(|key| store::normalize_work_key(&key).ok()),
    }))
}

async fn permalink(
    state: &AppState,
    channel_id: &str,
    ts: &str,
    settings: &AppSettings,
) -> Option<String> {
    state
        .external
        .slack_permalink(channel_id, ts, settings)
        .await
        .map_err(|e| eprintln!("[slack-threads] no permalink for {channel_id}: {e}"))
        .ok()
}

async fn try_record(
    state: &AppState,
    chat_id: Option<&str>,
    recipient: Option<SlackRecipient>,
    sent: &SlackMessage,
    shown_text: &str,
    settings: &AppSettings,
) -> Result<SlackThread, String> {
    if !is_slack_ts(&sent.ts) {
        return Err("Slack did not return the message's timestamp".to_string());
    }
    let recipient = match recipient {
        Some(recipient) => recipient,
        None => state
            .external
            .lookup_slack_recipient(&sent.channel, settings)
            .await
            .map_err(SlackFailure::into_message)?,
    };
    // Slack's channel differs from the one addressed when the message went to a person.
    let recipient = SlackRecipient {
        id: sent.channel.clone(),
        ..recipient
    };
    let root_ts = sent.thread_ts.clone().unwrap_or_else(|| sent.ts.clone());
    let permalink = permalink(state, &recipient.id, &root_ts, settings).await;
    // An Orchestrator thread's agent chat ID is its task ID.
    let link = match chat_id.filter(|id| id.starts_with("otask_")) {
        Some(id) => task_link(&state.db, id)?,
        None => None,
    };
    watch(
        &state.db,
        Watch {
            source: Source::Sent,
            recipient,
            root_ts,
            read_ts: sent.ts.clone(),
            subject: subject_from(shown_text),
            permalink,
            link,
        },
    )
}

/// Watches the conversation Slack just accepted a message into. The message is already sent,
/// so a failure comes back as a note for the result rather than as an error.
pub(crate) async fn record_sent(
    state: &AppState,
    chat_id: Option<&str>,
    recipient: Option<SlackRecipient>,
    sent: &SlackMessage,
    shown_text: &str,
    settings: &AppSettings,
) -> Option<String> {
    match try_record(state, chat_id, recipient, sent, shown_text, settings).await {
        Ok(thread) => {
            state
                .events
                .publish(ServerEvent::SlackThreadUpdated(thread));
            None
        }
        Err(e) => {
            eprintln!(
                "[slack-threads] sent to {} but could not watch it: {e}",
                sent.channel
            );
            Some(format!(
                "Sent, but replies to it will not show in Roger: {e}"
            ))
        }
    }
}

// ============================================================================
// Routes
// ============================================================================

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
    retry_after: Option<u64>,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: None,
        }
    }

    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "Slack thread not found")
    }
}

/// Store errors are the only bare strings these handlers raise.
impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl From<SlackFailure> for ApiError {
    fn from(failure: SlackFailure) -> Self {
        match failure {
            SlackFailure::BadInput(m) => Self::new(StatusCode::BAD_REQUEST, m),
            SlackFailure::Upstream(m) => Self::new(StatusCode::BAD_GATEWAY, m),
            SlackFailure::RateLimited {
                message,
                retry_after,
            } => Self {
                retry_after: Some(retry_after),
                ..Self::new(StatusCode::TOO_MANY_REQUESTS, message)
            },
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.message });
        if let Some(seconds) = self.retry_after {
            body["retry_after"] = json!(seconds);
        }
        (self.status, Json(body)).into_response()
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/orchestrator/slack-threads",
            get(api_list).post(api_watch_link),
        )
        .route("/api/orchestrator/slack-threads/{id}", delete(api_stop))
        .route(
            "/api/orchestrator/slack-threads/{id}/messages",
            get(api_messages).post(api_send),
        )
        .route(
            "/api/orchestrator/slack-threads/{id}/refresh",
            post(api_refresh),
        )
        .route("/api/orchestrator/slack-threads/{id}/read", post(api_read))
        .route("/api/orchestrator/slack-threads/{id}/added", post(api_added))
}

fn load(db: &Database, id: &str) -> Result<SlackThread, ApiError> {
    db.with_conn(|conn| find(conn, id))?
        .ok_or_else(ApiError::not_found)
}

fn thread_response(thread: Option<SlackThread>) -> ApiResult {
    let thread = thread.ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "thread": thread })))
}

async fn api_list(State(state): State<AppState>) -> ApiResult {
    Ok(Json(json!({ "threads": list_active(&state.db)? })))
}

#[derive(Deserialize)]
struct WatchLinkBody {
    #[serde(default)]
    url: String,
    task_id: Option<String>,
}

struct SlackLink {
    channel_id: String,
    ts: String,
    thread_ts: Option<String>,
}

/// `https://<team>.slack.com/archives/<conversation>/p<seconds><6-digit fraction>`
fn parse_slack_link(raw: &str) -> Option<SlackLink> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" || !url.host_str()?.ends_with(".slack.com") {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let ["archives", channel_id, message] = segments[..] else {
        return None;
    };
    let digits = message.strip_prefix('p')?;
    let (secs, fraction) = digits.split_at_checked(digits.len().checked_sub(6)?)?;
    let ts = format!("{secs}.{fraction}");
    let thread_ts = url
        .query_pairs()
        .find(|(key, _)| key == "thread_ts")
        .map(|(_, value)| value.into_owned());
    let valid = is_slack_id(channel_id, &['C', 'G', 'D'])
        && is_slack_ts(&ts)
        && thread_ts.as_deref().is_none_or(is_slack_ts);
    valid.then(|| SlackLink {
        channel_id: channel_id.to_string(),
        ts,
        thread_ts,
    })
}

async fn api_watch_link(
    State(state): State<AppState>,
    Json(body): Json<WatchLinkBody>,
) -> ApiResult {
    let target = parse_slack_link(&body.url)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, LINK_HELP))?;
    let link = match body.task_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => Some(
            task_link(&state.db, id)?
                .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Task not found"))?,
        ),
        None => None,
    };
    let settings = state.db.get_settings()?;
    let root = state
        .external
        .find_slack_root(
            &target.channel_id,
            target.thread_ts.as_deref().unwrap_or(&target.ts),
            &settings,
        )
        .await?;
    let recipient = state
        .external
        .lookup_slack_recipient(&target.channel_id, &settings)
        .await?;
    let permalink = permalink(&state, &recipient.id, &root.message.ts, &settings).await;
    let mut subject = subject_from(&root.message.text);
    if subject.is_empty() {
        subject = if root.has_files {
            "Shared a file".to_string()
        } else {
            "Slack message".to_string()
        };
    }
    let thread = watch(
        &state.db,
        Watch {
            source: Source::PastedLink,
            recipient,
            root_ts: root.message.ts.clone(),
            read_ts: root.message.ts,
            subject,
            permalink,
            link,
        },
    )?;
    Ok(Json(json!({ "thread": thread })))
}

async fn fetch(
    state: &AppState,
    thread: &SlackThread,
    newer_than: Option<&str>,
) -> Result<Vec<SlackThreadMessage>, ApiError> {
    let settings = state.db.get_settings()?;
    Ok(state
        .external
        .read_slack_conversation(
            &thread.channel_id,
            thread.channel_kind,
            &thread.thread_ts,
            newer_than,
            &settings,
        )
        .await?)
}

async fn api_messages(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let row = load(&state.db, &id)?;
    let messages = fetch(&state, &row, None).await?;
    let thread = update(&state.db, &id, |t| apply_seen(t, &messages))?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "thread": thread, "messages": messages })))
}

async fn api_refresh(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let row = load(&state.db, &id)?;
    let messages = fetch(&state, &row, row.last_read_ts.as_deref()).await?;
    thread_response(update(&state.db, &id, |t| apply_seen(t, &messages))?)
}

#[derive(Deserialize)]
struct SendBody {
    #[serde(default)]
    text: String,
}

async fn api_send(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendBody>,
) -> ApiResult {
    if body.text.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Type a message before sending",
        ));
    }
    let row = load(&state.db, &id)?;
    let settings = state.db.get_settings()?;
    let thread_ts = (!row.channel_kind.is_direct()).then_some(row.thread_ts.as_str());
    let message = state
        .external
        .send_slack_reply(&row.channel_id, &body.text, thread_ts, &settings)
        .await?;
    let marked = update(&state.db, &id, |t| {
        t.updated_at = now_rfc3339();
        advance_read(t, &message.message.ts);
    });
    // The reply is in Slack now: an error here would invite sending it twice.
    Ok(Json(match marked {
        Ok(thread) => {
            json!({ "thread": thread.unwrap_or(row), "message": message })
        }
        Err(e) => {
            eprintln!("[slack-threads] sent from {id} but could not mark it read: {e}");
            json!({ "thread": row, "message": message, "tracking_error": e })
        }
    }))
}

#[derive(Deserialize)]
struct TsBody {
    #[serde(default)]
    ts: String,
}

fn valid_ts(body: TsBody) -> Result<String, ApiError> {
    if !is_slack_ts(&body.ts) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "ts must be a Slack timestamp",
        ));
    }
    Ok(body.ts)
}

async fn api_read(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TsBody>,
) -> ApiResult {
    let ts = valid_ts(body)?;
    thread_response(update(&state.db, &id, |t| advance_read(t, &ts))?)
}

async fn api_added(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TsBody>,
) -> ApiResult {
    let ts = valid_ts(body)?;
    thread_response(update(&state.db, &id, |t| {
        let added = t.last_added_ts.as_deref().map(slack_ts_key);
        if added.is_none_or(|added| slack_ts_key(&ts) > added) {
            t.last_added_ts = Some(ts);
        }
    })?)
}

async fn api_stop(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let removed = state.db.with_conn(|conn| {
        conn.execute("DELETE FROM slack_threads WHERE id = ?1", params![id])
            .map_err(|e| format!("delete slack thread: {e}"))
    })?;
    if removed == 0 {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::slack::test_stub::{spawn, Stub};
    use crate::models::{ApprovalDecisionReq, ApprovalRequestRecord};
    use crate::runtime::agent_registry::AgentRegistry;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::task::JoinHandle;

    const DM: &str = "D01SAM00001";
    const CHANNEL: &str = "C01-ENG";
    const OWNER: &str = "U01OWNER001";
    const SAM: &str = "U02SAM00001";

    struct Server {
        base: String,
        state: AppState,
        stub: Stub,
        handles: [JoinHandle<()>; 2],
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.handles.iter().for_each(JoinHandle::abort);
        }
    }

    async fn server() -> Server {
        let (external, stub, stub_handle) = spawn().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Database::open_in_memory().unwrap();
        db.save_settings(&AppSettings {
            slack_user_token: "xoxp-test".into(),
            ..Default::default()
        })
        .unwrap();
        let mut state = AppState::new(db, AgentRegistry::open_in_temp().unwrap(), addr.port());
        state.external = external;
        let app = crate::server::build_app(state.clone(), Arc::new(String::new()));
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Server {
            base: format!("http://{addr}"),
            state,
            stub,
            handles: [handle, stub_handle],
        }
    }

    impl Server {
        async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
            let response = reqwest::Client::new()
                .request(method.parse().unwrap(), format!("{}{path}", self.base))
                .json(&body)
                .send()
                .await
                .unwrap();
            (
                response.status().as_u16(),
                response.json().await.unwrap_or(Value::Null),
            )
        }

        async fn threads(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
            self.call(
                method,
                &format!("/api/orchestrator/slack-threads{path}"),
                body,
            )
            .await
        }

        async fn list(&self) -> Vec<Value> {
            let (status, body) = self.threads("GET", "", Value::Null).await;
            assert_eq!(status, 200);
            body["threads"].as_array().unwrap().clone()
        }

        fn agent_post(&self, chat_id: &str, channel: &str, text: &str) -> JoinHandle<Value> {
            let token = self
                .state
                .session_tokens
                .mint(chat_id, "claude", "/tmp")
                .token;
            let request = reqwest::Client::new()
                .post(format!("{}/mcp/integrations", self.base))
                .bearer_auth(token)
                .json(&json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {
                        "name": "slack_post",
                        "arguments": { "channel": channel, "text": text }
                    }
                }));
            tokio::spawn(async move { request.send().await.unwrap().json().await.unwrap() })
        }

        async fn pending(&self) -> ApprovalRequestRecord {
            for _ in 0..1000 {
                if let Some(record) = self.state.approval_gate.list_pending().await.pop() {
                    return record;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            panic!("no approval was requested");
        }

        async fn decide(&self, id: &str, decision: &str, edited_payload: Option<Value>) {
            self.state
                .approval_gate
                .resolve(
                    id,
                    ApprovalDecisionReq {
                        decision: decision.into(),
                        edited_payload,
                        reason: None,
                    },
                )
                .await
                .unwrap();
        }

        fn history(&self, messages: Vec<Value>) {
            self.stub.lock().unwrap().history = Some(messages);
        }
    }

    fn message(user: &str, ts: &str, thread_ts: Option<&str>, text: &str) -> Value {
        json!({ "user": user, "ts": ts, "thread_ts": thread_ts, "text": text })
    }

    fn sent(id: &str, kind: ConversationKind, ts: &str, subject: &str) -> Watch {
        Watch {
            source: Source::Sent,
            recipient: SlackRecipient {
                id: id.into(),
                label: "Sam Smith".into(),
                kind,
            },
            root_ts: ts.into(),
            read_ts: ts.into(),
            subject: subject.into(),
            permalink: None,
            link: None,
        }
    }

    fn texts(body: &Value) -> Vec<&str> {
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["text"].as_str().unwrap())
            .collect()
    }

    fn task(db: &Database) -> String {
        store::create_task(
            db,
            store::CreateOrchTaskParams {
                title: "Exports".into(),
                goal: "Plan exports".into(),
                work_key: Some("ENG-179".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn only_messages_slack_accepted_are_watched() {
        let server = server().await;
        let task_id = task(&server.state.db);

        let call = server.agent_post(&task_id, SAM, "Who owns the export format?");
        let prompt = server.pending().await;
        server.decide(&prompt.id, "reject", None).await;
        call.await.unwrap();
        assert!(server.list().await.is_empty());

        server
            .stub
            .lock()
            .unwrap()
            .failures
            .insert("chat.postMessage", ("not_in_channel", None));
        let call = server.agent_post(&task_id, SAM, "Who owns the export format?");
        let prompt = server.pending().await;
        server.decide(&prompt.id, "approve", None).await;
        call.await.unwrap();
        assert!(server.list().await.is_empty());

        server.stub.lock().unwrap().failures.clear();
        let call = server.agent_post(&task_id, SAM, "Who owns the export format?");
        let prompt = server.pending().await;
        server.decide(&prompt.id, "approve", None).await;
        call.await.unwrap();
        let rows = server.list().await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["channel_id"], DM);
        assert_eq!(rows[0]["channel_kind"], "dm");
        assert_eq!(rows[0]["task_id"], task_id.as_str());
        assert_eq!(rows[0]["work_key"], "ENG-179");
        assert_eq!(rows[0]["subject"], "Who owns the export format?");
        assert_eq!(rows[0]["unread_count"], 0);
        assert!(rows[0]["permalink"].is_string());
    }

    #[tokio::test]
    async fn a_redirected_post_watches_where_it_really_went() {
        let server = server().await;
        let call = server.agent_post("chat-a", "#engineering", "<@U02SAM00001> who pays?");
        let prompt = server.pending().await;
        let mut edited = prompt.payload.clone();
        edited["channel"] = json!("C02OPS00001");
        server.decide(&prompt.id, "approve", Some(edited)).await;
        call.await.unwrap();

        let rows = server.list().await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["channel_id"], "C02OPS00001");
        assert_eq!(rows[0]["channel_label"], "Alpha-ops");
        assert_eq!(rows[0]["channel_kind"], "private_channel");
        assert_eq!(rows[0]["subject"], "@Sam Smith who pays?");
    }

    #[test]
    fn second_dm_keeps_the_conversation_and_a_lapsed_one_restarts() {
        let db = Database::open_in_memory().unwrap();
        let first = watch(&db, sent(DM, ConversationKind::Dm, "100.000001", "First")).unwrap();
        update(&db, &first.id, |t| {
            t.unread_count = 2;
            t.last_added_ts = Some("101.000001".into());
        })
        .unwrap();

        let again = watch(&db, sent(DM, ConversationKind::Dm, "200.000001", "Second")).unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.thread_ts, "100.000001");
        assert_eq!(again.last_read_ts.as_deref(), Some("100.000001"));
        assert_eq!(again.unread_count, 2);
        assert_eq!(again.subject, "Second");

        update(&db, &first.id, |t| {
            t.updated_at = "2020-01-01T00:00:00.000000Z".into()
        })
        .unwrap();
        assert!(list_active(&db).unwrap().is_empty());
        let restarted = watch(&db, sent(DM, ConversationKind::Dm, "300.000001", "Third")).unwrap();
        assert_eq!(restarted.id, first.id);
        assert_eq!(restarted.thread_ts, "300.000001");
        assert_eq!(restarted.last_added_ts, None);
        assert_eq!(restarted.unread_count, 0);
        assert_eq!(list_active(&db).unwrap().len(), 1);
    }

    #[test]
    fn channels_are_watched_per_thread() {
        let db = Database::open_in_memory().unwrap();
        for ts in ["100.000001", "200.000001", "100.000001"] {
            watch(&db, sent(CHANNEL, ConversationKind::Channel, ts, "Hi")).unwrap();
        }
        assert_eq!(list_active(&db).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn long_channel_thread_shows_the_newest_reply() {
        let server = server().await;
        let root = "1000.000000";
        let mut messages = vec![message(OWNER, root, None, "Question")];
        messages.extend((1..=450).map(|n| {
            message(
                SAM,
                &format!("{}.000000", 1000 + n),
                Some(root),
                &format!("Reply {n}"),
            )
        }));
        messages.push(message(SAM, "1002.500000", None, "Unrelated chatter"));
        server.history(messages);
        server.stub.lock().unwrap().page_size = Some(200);
        let row = watch(
            &server.state.db,
            sent(CHANNEL, ConversationKind::Channel, root, "Question"),
        )
        .unwrap();

        let (status, body) = server
            .threads("GET", &format!("/{}/messages", row.id), Value::Null)
            .await;
        assert_eq!(status, 200, "{body}");
        let texts = texts(&body);
        assert_eq!(texts.len(), 451);
        assert_eq!(texts.last(), Some(&"Reply 450"));
        assert!(!texts.contains(&"Unrelated chatter"));
    }

    #[tokio::test]
    async fn dm_shows_everything_since_and_counts_only_their_replies() {
        let server = server().await;
        let root = "1000.000000";
        let mut parent = message(OWNER, root, None, "Question");
        parent["reply_count"] = json!(1);
        parent["latest_reply"] = json!("1003.000000");
        server.history(vec![
            message(SAM, "900.000000", None, "Before"),
            parent,
            message(SAM, "1001.000000", None, "Plain reply"),
            message(OWNER, "1002.000000", None, "Mine"),
            message(SAM, "1003.000000", Some(root), "Threaded reply"),
        ]);
        let row = watch(
            &server.state.db,
            sent(DM, ConversationKind::Dm, root, "Question"),
        )
        .unwrap();
        let path = |action: &str| format!("/{}/{action}", row.id);

        let (_, body) = server.threads("POST", &path("refresh"), json!({})).await;
        assert_eq!(body["thread"]["unread_count"], 2);
        let (_, body) = server.threads("GET", &path("messages"), Value::Null).await;
        assert_eq!(
            texts(&body),
            ["Question", "Plain reply", "Mine", "Threaded reply"]
        );
        assert_eq!(body["messages"][2]["is_self"], true);

        let (_, body) = server
            .threads("POST", &path("read"), json!({ "ts": "1003.000000" }))
            .await;
        assert_eq!(body["thread"]["unread_count"], 0);
        let (_, body) = server
            .threads("POST", &path("read"), json!({ "ts": "1001.000000" }))
            .await;
        assert_eq!(body["thread"]["last_read_ts"], "1003.000000");
    }

    #[test]
    fn a_refresh_that_started_before_a_read_cannot_undo_it() {
        let db = Database::open_in_memory().unwrap();
        let row = watch(&db, sent(DM, ConversationKind::Dm, "100.000000", "Hi")).unwrap();
        let fetched = [SlackThreadMessage {
            message: SlackMessage {
                ts: "101.000000".into(),
                channel: DM.into(),
                user: SAM.into(),
                author: "Sam Smith".into(),
                is_app: false,
                text: "Yes".into(),
                thread_ts: None,
                reply_count: 0,
                created_at: created_at_from_ts("101.000000"),
            },
            is_self: false,
            has_files: false,
        }];
        update(&db, &row.id, |t| advance_read(t, "101.000000")).unwrap();
        let after = update(&db, &row.id, |t| apply_seen(t, &fetched))
            .unwrap()
            .unwrap();
        assert_eq!(after.unread_count, 0);
        assert_eq!(after.last_read_ts.as_deref(), Some("101.000000"));
    }

    #[tokio::test]
    async fn panel_replies_go_to_the_right_place_without_approval() {
        let server = server().await;
        let db = &server.state.db;
        let dm = watch(db, sent(DM, ConversationKind::Dm, "100.000001", "Hi")).unwrap();
        let thread = watch(
            db,
            sent(CHANNEL, ConversationKind::Channel, "100.000001", "Hi"),
        )
        .unwrap();
        for id in [&dm.id, &thread.id] {
            let (status, body) = server
                .threads(
                    "POST",
                    &format!("/{id}/messages"),
                    json!({ "text": "A < B & C" }),
                )
                .await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["message"]["text"], "A < B & C");
            assert_eq!(body["message"]["is_self"], true);
        }
        let posts = server.stub.lock().unwrap().calls_to("chat.postMessage");
        assert_eq!(posts[0].params["channel"], DM);
        assert!(!posts[0].params.contains_key("thread_ts"));
        assert_eq!(posts[1].params["channel"], CHANNEL);
        assert_eq!(posts[1].params["thread_ts"], "100.000001");
        assert_eq!(posts[1].params["text"], "A &lt; B &amp; C");
        assert!(db.list_approval_records(10).unwrap().is_empty());

        let (status, _) = server
            .threads(
                "POST",
                &format!("/{}/messages", dm.id),
                json!({ "text": " " }),
            )
            .await;
        assert_eq!(status, 400);
    }

    #[tokio::test]
    async fn slack_text_is_readable_and_rate_limits_say_how_long() {
        let server = server().await;
        server.history(vec![message(
            SAM,
            "100.000001",
            None,
            "R&amp;D: <https://x.test|the doc> &lt;b&gt; <mailto:a@b.test|a@b.test> &amp;lt;",
        )]);
        let row = watch(
            &server.state.db,
            sent(DM, ConversationKind::Dm, "100.000001", "Hi"),
        )
        .unwrap();
        let path = format!("/{}/messages", row.id);
        let (_, body) = server.threads("GET", &path, Value::Null).await;
        assert_eq!(
            texts(&body),
            ["R&D: the doc (https://x.test) <b> a@b.test &lt;"]
        );

        server
            .stub
            .lock()
            .unwrap()
            .rate_limits
            .insert("conversations.history", (usize::MAX, 30));
        let (status, body) = server.threads("GET", &path, Value::Null).await;
        assert_eq!(status, 429);
        assert_eq!(body["retry_after"], 30);
        assert!(body["error"].is_string());
    }

    #[test]
    fn slack_links() {
        let link = |url: &str| parse_slack_link(url).map(|l| (l.channel_id, l.ts, l.thread_ts));
        assert_eq!(
            link(" https://acme.slack.com/archives/C0123ABCD/p1713000100000100 "),
            Some(("C0123ABCD".into(), "1713000100.000100".into(), None))
        );
        assert_eq!(
            link("https://acme.slack.com/archives/C0123ABCD/p1713000200000100?thread_ts=1713000100.000100&cid=C0123ABCD"),
            Some((
                "C0123ABCD".into(),
                "1713000200.000100".into(),
                Some("1713000100.000100".into())
            ))
        );
        assert!(link("https://acme.slack.com/archives/D0123ABCD/p1713000100000100").is_some());
        for bad in [
            "",
            "not a link",
            "http://acme.slack.com/archives/C0123ABCD/p1713000100000100",
            "https://slack.com.evil.test/archives/C0123ABCD/p1713000100000100",
            "https://acme.slack.com/archives/C0123ABCD",
            "https://acme.slack.com/archives/C0123ABCD/p12",
            "https://acme.slack.com/archives/C0123ABCD/p1713000100000100?thread_ts=nope",
        ] {
            assert!(link(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn deleting_a_task_keeps_its_conversation() {
        let db = Database::open_in_memory().unwrap();
        let task_id = task(&db);
        let link = task_link(&db, &task_id).unwrap();
        let row = watch(
            &db,
            Watch {
                link,
                ..sent(DM, ConversationKind::Dm, "100.000001", "Hi")
            },
        )
        .unwrap();
        assert_eq!(row.task_id.as_deref(), Some(task_id.as_str()));
        assert!(store::delete_task(&db, &task_id).unwrap());
        let kept = list_active(&db).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].task_id, None);
        assert_eq!(kept[0].work_key.as_deref(), Some("ENG-179"));
    }
}
