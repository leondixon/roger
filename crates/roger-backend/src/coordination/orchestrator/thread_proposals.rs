use super::side_chat_common::{
    deserialize_optional_nullable, err_resp, strip_tagged_edits, EditTagScanner, ScannerEvent,
};
use super::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use super::store::{self, CreateThreadProposalParams, DismissProposalError};
use super::types::{
    compact_single_line, OrchEvent, OrchThreadProposal, ThreadProposalStatus,
};
use crate::app::AppState;
use crate::db::Database;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{patch, post},
    Json, Router,
};
use roger_protocol::{
    merged_work_type_index, DismissThreadProposalBody, PatchThreadProposalBody,
    ThreadProposalResponse,
};
use serde::Deserialize;
use serde_json::json;
use std::path::Path as FsPath;

pub(super) const THREAD_PROPOSAL_OPEN: &str = "<new-thread>";
pub(super) const THREAD_PROPOSAL_CLOSE: &str = "</new-thread>";
pub(super) const MAX_PROPOSALS_PER_MESSAGE: usize = 4;

#[derive(Debug)]
pub(super) struct ThreadProposalScanner(EditTagScanner);

impl Default for ThreadProposalScanner {
    fn default() -> Self {
        Self(EditTagScanner::new(
            THREAD_PROPOSAL_OPEN,
            THREAD_PROPOSAL_CLOSE,
        ))
    }
}

impl ThreadProposalScanner {
    pub(super) fn push(&mut self, chunk: &str) -> Vec<ScannerEvent> {
        self.0.push(chunk)
    }

    pub(super) fn finish(self) -> Vec<ScannerEvent> {
        self.0.finish()
    }
}

pub(super) fn strip_thread_proposals(content: &str) -> String {
    strip_tagged_edits(content, THREAD_PROPOSAL_OPEN, THREAD_PROPOSAL_CLOSE)
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ParsedThreadProposal {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub project_id: Option<Option<String>>,
    #[serde(default)]
    pub work_type: Option<String>,
    #[serde(default)]
    pub work_key: Option<String>,
}

fn unwrap_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
    {
        if let Some(inner) = rest.trim().strip_suffix("```") {
            return inner.trim();
        }
    }
    trimmed
}

pub(super) fn parse_thread_proposal_block(raw: &str) -> Option<ParsedThreadProposal> {
    let body = unwrap_code_fence(raw);
    let mut parsed: ParsedThreadProposal = serde_json::from_str(body).ok()?;
    let title = parsed.title.trim().to_string();
    let prompt = parsed.prompt.trim().to_string();
    if title.is_empty() && prompt.is_empty() {
        return None;
    }
    parsed.title = if title.is_empty() {
        compact_single_line(&prompt, 80)
    } else {
        title
    };
    parsed.prompt = if prompt.is_empty() {
        parsed.title.clone()
    } else {
        prompt
    };
    Some(parsed)
}

fn is_explicit_no_repo(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("__no_repo__")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("null")
}

pub(super) fn resolve_project_id_value(db: &Database, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_explicit_no_repo(trimmed) {
        return None;
    }
    let projects = db.list_projects().unwrap_or_default();
    if let Some(p) = projects.iter().find(|p| p.id == trimmed) {
        return Some(p.id.clone());
    }
    if let Some(p) = projects
        .iter()
        .find(|p| p.name.trim().eq_ignore_ascii_case(trimmed))
    {
        return Some(p.id.clone());
    }
    if let Some(p) = projects.iter().find(|p| {
        FsPath::new(p.path.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|base| base.eq_ignore_ascii_case(trimmed))
    }) {
        return Some(p.id.clone());
    }
    None
}

pub(super) fn normalize_proposal_project_id(
    db: &Database,
    raw: Option<Option<&str>>,
    fallback_project_id: Option<&str>,
) -> Option<String> {
    match raw {
        Some(None) => None,
        Some(Some(val)) => {
            if is_explicit_no_repo(val) {
                None
            } else {
                resolve_project_id_value(db, val)
                    .or_else(|| fallback_project_id.and_then(|f| resolve_project_id_value(db, f)))
            }
        }
        None => fallback_project_id.and_then(|f| resolve_project_id_value(db, f)),
    }
}

pub(super) fn normalize_proposal_work_type(
    db: &Database,
    raw: Option<&str>,
    has_project: bool,
) -> String {
    let settings = db.get_settings().unwrap_or_default();
    let index = merged_work_type_index(&settings.work_type_index_overrides);
    if let Some(candidate) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(entry) = index
            .iter()
            .find(|e| e.slug.eq_ignore_ascii_case(candidate))
        {
            return entry.slug.clone();
        }
    }
    if has_project {
        "bounded_feature".to_string()
    } else {
        "codebase_research".to_string()
    }
}

pub(super) fn persist_parsed_proposals(
    state: &AppState,
    chat_kind: &str,
    chat_id: &str,
    message_id: &str,
    fallback_project_id: Option<&str>,
    parsed: Vec<ParsedThreadProposal>,
) -> Vec<OrchThreadProposal> {
    let mut persisted = Vec::new();
    for (idx, item) in parsed.into_iter().take(MAX_PROPOSALS_PER_MESSAGE).enumerate() {
        let project_id = normalize_proposal_project_id(
            &state.db,
            item.project_id.as_ref().map(|o| o.as_deref()),
            fallback_project_id,
        );
        let work_type =
            normalize_proposal_work_type(&state.db, item.work_type.as_deref(), project_id.is_some());
        let work_key = item
            .work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|k| store::normalize_work_key(k).ok());
        if let Ok(proposal) = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                chat_kind,
                chat_id,
                message_id,
                title: &item.title,
                prompt: &item.prompt,
                project_id: project_id.as_deref(),
                work_type: &work_type,
                work_key: work_key.as_deref(),
                position: Some(idx as i64),
            },
        ) {
            state.orchestrator.publish_event(
                state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(proposal.clone()),
                },
            );
            persisted.push(proposal);
        }
    }
    persisted
}

pub(super) fn build_thread_proposal_context_block(db: &Database) -> String {
    let mut lines = vec![
        "### Proposing New Threads".to_string(),
        "This chat is strictly read-only: you cannot edit files or spawn threads directly. Whenever the user asks to start work or you propose concrete follow-up threads, emit inline JSON blocks wrapped in `<new-thread>` and `</new-thread>` tags (at most 4 per reply) so the user can review and start each thread in one click:".to_string(),
        r#"<new-thread>{"title":"Short action title","prompt":"Self-contained instructions for the new thread","project_id":"<project_id or null>","work_type":"<work_type_slug>","work_key":null}</new-thread>"#.to_string(),
        "- The block must be valid JSON (escape newlines as \\n and double quotes as \\\").".to_string(),
        "- Use `\"project_id\": null` for repo-less research, or pick an ID from Registered Projects below.".to_string(),
        "- Omit new-thread blocks for pure Q&A when no follow-up thread is requested or warranted.".to_string(),
    ];

    let projects = db.list_projects().unwrap_or_default();
    if !projects.is_empty() {
        lines.push(String::new());
        lines.push("Registered Projects:".to_string());
        for p in projects {
            lines.push(format!("- `{}` — {} (`{}`)", p.id, p.name, p.path));
        }
    }

    let settings = db.get_settings().unwrap_or_default();
    let index = merged_work_type_index(&settings.work_type_index_overrides);
    if !index.is_empty() {
        lines.push(String::new());
        lines.push("Work Type Index (`slug` -> `slot`):".to_string());
        let compact: Vec<String> = index
            .iter()
            .map(|e| format!("`{}` -> `{}`", e.slug, e.slot.as_str()))
            .collect();
        lines.push(compact.join(", "));
    }

    lines.join("\n")
}

fn collect_source_task_ids(db: &Database, proposal: &OrchThreadProposal) -> Vec<String> {
    let raw_ids: Vec<String> = match proposal.chat_kind.as_str() {
        "standalone" => store::get_standalone_chat(db, &proposal.chat_id)
            .ok()
            .flatten()
            .map(|chat| {
                chat.context_items
                    .into_iter()
                    .filter(|item| item.kind.trim().eq_ignore_ascii_case("thread"))
                    .map(|item| item.ref_id.trim().to_string())
                    .filter(|id| !id.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        "plan_side" => store::get_plan_side_chat(db, &proposal.chat_id)
            .ok()
            .flatten()
            .map(|chat| vec![chat.task_id])
            .unwrap_or_default(),
        "artifact_side" => store::get_artifact_side_chat(db, &proposal.chat_id)
            .ok()
            .flatten()
            .map(|chat| vec![chat.task_id])
            .unwrap_or_default(),
        "decision" => store::get_decision(db, &proposal.chat_id)
            .ok()
            .flatten()
            .map(|dec| vec![dec.task_id])
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    raw_ids
        .into_iter()
        .filter(|id| store::get_task(db, id).ok().flatten().is_some())
        .collect()
}

fn apply_proposal_patch(
    db: &Database,
    existing: &OrchThreadProposal,
    body: &PatchThreadProposalBody,
) -> Result<Option<OrchThreadProposal>, (StatusCode, String)> {
    let project_patch: Option<Option<String>> = match body.project_id.as_ref() {
        Some(None) => Some(None),
        Some(Some(raw)) => {
            if is_explicit_no_repo(raw) {
                Some(None)
            } else {
                let resolved = resolve_project_id_value(db, raw).ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        format!("Project '{raw}' not found"),
                    )
                })?;
                Some(Some(resolved))
            }
        }
        None => None,
    };

    let effective_has_project = match &project_patch {
        Some(p) => p.is_some(),
        None => existing.project_id.is_some(),
    };

    let work_type_patch = body
        .work_type
        .as_deref()
        .map(|raw| normalize_proposal_work_type(db, Some(raw), effective_has_project));

    let work_key_patch: Option<Option<String>> = match body.work_key.as_ref() {
        Some(None) => Some(None),
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Some(None)
            } else {
                let norm = store::normalize_work_key(trimmed)
                    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
                Some(Some(norm))
            }
        }
        None => None,
    };

    store::update_thread_proposal(
        db,
        &existing.id,
        body.title.as_deref(),
        body.prompt.as_deref(),
        project_patch.as_ref().map(|o| o.as_deref()),
        work_type_patch.as_deref(),
        work_key_patch.as_ref().map(|o| o.as_deref()),
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[inline(never)]
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/orchestrator/thread-proposals/{id}",
            patch(api_patch_thread_proposal),
        )
        .route(
            "/api/orchestrator/thread-proposals/{id}/start",
            post(api_start_thread_proposal),
        )
        .route(
            "/api/orchestrator/thread-proposals/{id}/dismiss",
            post(api_dismiss_thread_proposal),
        )
}

pub(super) async fn api_patch_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PatchThreadProposalBody>,
) -> Response {
    let existing = match store::get_thread_proposal(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if existing.status == ThreadProposalStatus::Started {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Thread proposal '{id}' has already started"),
        );
    }
    let updated = match apply_proposal_patch(&state.db, &existing, &body) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ThreadProposalUpdated {
            proposal: Box::new(updated.clone()),
        },
    );
    Json(ThreadProposalResponse { proposal: updated }).into_response()
}

pub(super) async fn api_start_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let patch_body: PatchThreadProposalBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        PatchThreadProposalBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let existing = match store::get_thread_proposal(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if existing.status != ThreadProposalStatus::Pending {
        return err_resp(
            StatusCode::CONFLICT,
            format!(
                "Thread proposal '{id}' is already {}",
                existing.status.as_str()
            ),
        );
    }

    let has_patch = patch_body.title.is_some()
        || patch_body.prompt.is_some()
        || patch_body.project_id.is_some()
        || patch_body.work_type.is_some()
        || patch_body.work_key.is_some();
    if has_patch {
        if let Err((status, msg)) = apply_proposal_patch(&state.db, &existing, &patch_body) {
            return err_resp(status, msg);
        }
    }

    let claimed = match store::claim_thread_proposal_for_start(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return err_resp(
                StatusCode::CONFLICT,
                format!("Thread proposal '{id}' is already started or dismissed"),
            )
        }
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let source_task_ids = collect_source_task_ids(&state.db, &claimed);
    let spawn_req = SpawnTaskRequest {
        title: claimed.title.clone(),
        goal: Some(claimed.prompt.clone()),
        prompt: Some(claimed.prompt.clone()),
        source_task_ids,
        project_id: claimed.project_id.clone(),
        work_type: Some(claimed.work_type.clone()),
        work_key: claimed.work_key.clone(),
        consume_pending_launcher_node: false,
        start: true,
        ..Default::default()
    };

    match spawn_orchestrator_task(&state, spawn_req).await {
        Ok(outcome) => {
            let updated = match store::complete_thread_proposal_start(
                &state.db,
                &id,
                &outcome.task.id,
            ) {
                Ok(Some(p)) => p,
                Ok(None) => claimed,
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
            state.orchestrator.publish_event(
                &state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(updated.clone()),
                },
            );
            Json(json!({
                "proposal": updated,
                "task": outcome.task,
            }))
            .into_response()
        }
        Err(err) => {
            let _ = store::release_thread_proposal_start_claim(&state.db, &id);
            err_resp(err.status_code(), err.into_message())
        }
    }
}

pub(super) async fn api_dismiss_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed: DismissThreadProposalBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        DismissThreadProposalBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    match store::set_thread_proposal_dismissed(&state.db, &id, parsed.dismissed) {
        Ok(updated) => {
            state.orchestrator.publish_event(
                &state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(updated.clone()),
                },
            );
            Json(ThreadProposalResponse { proposal: updated }).into_response()
        }
        Err(DismissProposalError::NotFound) => {
            err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found"))
        }
        Err(DismissProposalError::AlreadyStarted) => err_resp(
            StatusCode::CONFLICT,
            format!("Thread proposal '{id}' has already started"),
        ),
        Err(DismissProposalError::Storage(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::artifact_side_chat::strip_artifact_edits;
    use crate::coordination::orchestrator::decision_chat::read_only_settings;
    use crate::coordination::orchestrator::plan_side_chat::strip_plan_edits;
    use crate::coordination::orchestrator::store::{
        CreateOrchStandaloneChatParams, CreateOrchTaskParams,
    };
    use crate::http::build_router;
    use crate::models::{AttachedContextItem, CreateProjectReq};
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use std::path::PathBuf;
    use tokio::net::TcpListener;
    use uuid::Uuid;

    async fn spawn_test_server() -> (String, AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-tprop-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let app = build_router(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state, tmp)
    }

    #[tokio::test]
    async fn thread_proposal_streaming_standalone_chat_strips_tags_and_normalizes() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("alpha-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Alpha Service",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let ro = read_only_settings(&state);
        assert_eq!(ro.antigravity_permission_mode, "plan");
        assert_eq!(ro.claude_permission_mode, "plan");

        let ctx_block = build_thread_proposal_context_block(&state.db);
        assert!(ctx_block.contains("Alpha Service"));
        assert!(ctx_block.contains(&project.id));
        assert!(ctx_block.contains("<new-thread>"));
        assert!(ctx_block.contains("bounded_feature"));

        let client = reqwest::Client::new();
        let created: Value = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({
                "model_override": "mock::mock-default",
                "title": "Proposal test"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let prompt_with_blocks = concat!(
            "promptcheck Here are two threads to kick off.\n",
            "<new-thread>{\"title\":\"Fix auth middleware\",\"prompt\":\"Audit and fix JWT expiry check\",\"project_id\":\"alpha service\",\"work_type\":\"nonexistent_slug\",\"work_key\":\"eng-42\"}</new-thread>\n",
            "<new-thread>{\"title\":\"Research caching options\",\"prompt\":\"Compare in-memory caches\",\"project_id\":null,\"work_type\":\"unknown_research\"}</new-thread>\n",
            "Let me know if you want to tweak them."
        );

        let sse_body = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/stream"))
            .json(&json!({ "content": prompt_with_blocks }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert!(
            sse_body.contains("event: thread_proposal"),
            "expected thread_proposal SSE event in:\n{sse_body}"
        );
        assert!(
            sse_body.contains("event: done"),
            "expected done SSE event in:\n{sse_body}"
        );

        let delta_lines: Vec<&str> = sse_body
            .lines()
            .zip(sse_body.lines().skip(1))
            .filter_map(|(ev, data)| (ev == "event: delta").then_some(data))
            .collect();
        let combined_deltas = delta_lines.join("\n");
        assert!(
            !combined_deltas.contains("<new-thread>") && !combined_deltas.contains("</new-thread>"),
            "raw <new-thread> tags leaked into streamed deltas:\n{combined_deltas}"
        );

        let listed: Value = client
            .get(format!("{base}/api/orchestrator/side-chats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat = listed["side_chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == chat_id)
            .unwrap();
        let assistant_msg = chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .unwrap();
        let saved_content = assistant_msg["content"].as_str().unwrap();
        assert!(!saved_content.contains("<new-thread>"));
        assert!(!saved_content.contains("</new-thread>"));

        let proposals = assistant_msg["thread_proposals"].as_array().unwrap();
        let auth_prop = proposals
            .iter()
            .find(|p| p["title"] == "Fix auth middleware")
            .expect("Fix auth middleware proposal should be persisted");
        assert!(auth_prop["id"].as_str().unwrap().starts_with("tprop_"));
        assert_eq!(auth_prop["project_id"], project.id);
        assert_eq!(auth_prop["work_type"], "bounded_feature");
        assert_eq!(auth_prop["work_key"], "ENG-42");
        assert_eq!(auth_prop["status"], "pending");

        let research_prop = proposals
            .iter()
            .find(|p| p["title"] == "Research caching options")
            .expect("Research caching options proposal should be persisted");
        assert!(research_prop["project_id"].is_null());
        assert_eq!(research_prop["work_type"], "codebase_research");
        assert_eq!(research_prop["status"], "pending");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn thread_proposal_http_patch_start_conflict_and_dismiss_undo() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("beta-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Beta Repo",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let source_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Source audit thread".to_string(),
                goal: "Audit auth".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: Some(&project.id),
                title: "Followup planning",
                model_override: Some("mock::mock-default"),
                context_items: &[AttachedContextItem {
                    id: "ctx_t1".to_string(),
                    kind: "thread".to_string(),
                    ref_id: source_task.id.clone(),
                    title: source_task.title.clone(),
                    subtitle: String::new(),
                    snippet: String::new(),
                    url: None,
                    metadata: None,
                }],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Ready to spin up follow-ups.",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let p1 = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                title: "Initial title",
                prompt: "Initial prompt",
                project_id: None,
                work_type: "codebase_research",
                work_key: None,
                position: Some(0),
            },
        )
        .unwrap();
        let p2 = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                title: "Second proposal",
                prompt: "Second prompt",
                project_id: Some(&project.id),
                work_type: "bounded_feature",
                work_key: None,
                position: Some(1),
            },
        )
        .unwrap();

        let client = reqwest::Client::new();

        let patched: Value = client
            .patch(format!("{base}/api/orchestrator/thread-proposals/{}", p1.id))
            .json(&json!({
                "title": "Refined auth fix",
                "prompt": "Update JWT validation and add regression tests",
                "project_id": "beta-repo",
                "work_type": "bounded_feature",
                "work_key": "eng-99"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["proposal"]["title"], "Refined auth fix");
        assert_eq!(patched["proposal"]["project_id"], project.id);
        assert_eq!(patched["proposal"]["work_type"], "bounded_feature");
        assert_eq!(patched["proposal"]["work_key"], "ENG-99");

        let started_resp = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p1.id
            ))
            .json(&json!({
                "title": "Final auth fix title"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(started_resp.status(), StatusCode::OK);
        let started: Value = started_resp.json().await.unwrap();
        let task_id = started["task"]["id"].as_str().unwrap().to_string();
        assert!(task_id.starts_with("otask_"));
        assert_eq!(started["task"]["title"], "Final auth fix title");
        assert_eq!(started["task"]["work_key"], "ENG-99");
        assert_eq!(started["task"]["source_task_ids"], json!([source_task.id]));
        assert_eq!(started["proposal"]["status"], "started");
        assert_eq!(started["proposal"]["spawned_task_id"], task_id);

        let second_start = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p1.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(second_start.status(), StatusCode::CONFLICT);

        let dismiss_started = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p1.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(dismiss_started.status(), StatusCode::CONFLICT);

        let dismissed: Value = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p2.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dismissed["proposal"]["status"], "dismissed");

        let start_dismissed = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p2.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(start_dismissed.status(), StatusCode::CONFLICT);

        let undone: Value = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p2.id
            ))
            .json(&json!({ "dismissed": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(undone["proposal"]["status"], "pending");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn thread_proposal_chained_scanning_with_plan_and_artifact_edits() {
        let raw = concat!(
            "Intro prose. ",
            "<plan-edit>{\"summary\":\"Update step 1\",\"spec_edits\":[],\"question_updates\":[]}</plan-edit>",
            " Middle prose. ",
            "<new-thread>{\"title\":\"Follow-up A\",\"prompt\":\"Do A\"}</new-thread>",
            " Trailing prose."
        );

        let mut plan_scanner = EditTagScanner::new("<plan-edit>", "</plan-edit>");
        let mut proposal_scanner = ThreadProposalScanner::default();
        let mut streamed_text = String::new();
        let mut plan_blocks = Vec::new();
        let mut proposals = Vec::new();

        for chunk in raw.as_bytes().chunks(7) {
            let s = std::str::from_utf8(chunk).unwrap();
            for ev in plan_scanner.push(s) {
                match ev {
                    ScannerEvent::Text(t) => {
                        for pev in proposal_scanner.push(&t) {
                            match pev {
                                ScannerEvent::Text(clean) => streamed_text.push_str(&clean),
                                ScannerEvent::EditBlock(b) => {
                                    if let Some(p) = parse_thread_proposal_block(&b) {
                                        proposals.push(p);
                                    }
                                }
                            }
                        }
                    }
                    ScannerEvent::EditBlock(b) => plan_blocks.push(b),
                }
            }
        }
        for ev in plan_scanner.finish() {
            if let ScannerEvent::Text(t) = ev {
                for pev in proposal_scanner.push(&t) {
                    match pev {
                        ScannerEvent::Text(clean) => streamed_text.push_str(&clean),
                        ScannerEvent::EditBlock(b) => {
                            if let Some(p) = parse_thread_proposal_block(&b) {
                                proposals.push(p);
                            }
                        }
                    }
                }
            }
        }
        for pev in proposal_scanner.finish() {
            if let ScannerEvent::Text(clean) = pev {
                streamed_text.push_str(&clean);
            }
        }

        assert_eq!(plan_blocks.len(), 1);
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].title, "Follow-up A");
        assert_eq!(streamed_text, "Intro prose.  Middle prose.  Trailing prose.");
        assert_eq!(
            strip_thread_proposals(&strip_plan_edits(raw)),
            "Intro prose.  Middle prose.  Trailing prose."
        );

        let artifact_raw = concat!(
            "Before ",
            "<artifact-edit>{\"summary\":\"Fix typo\",\"content_edits\":[]}</artifact-edit>",
            " Between ",
            "<new-thread>{\"title\":\"Follow-up B\",\"prompt\":\"Do B\"}</new-thread>",
            " After"
        );
        assert_eq!(
            strip_thread_proposals(&strip_artifact_edits(artifact_raw)),
            "Before  Between  After"
        );
    }
}
