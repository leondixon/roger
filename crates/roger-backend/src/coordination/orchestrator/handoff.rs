use std::collections::HashSet;

use serde_json::{json, Value};

use crate::db::Database;
use crate::coordination::state::AppState;

use super::routes::read_artifact_text;
use super::runner::resolve_task_workspace;
use super::store;
use super::types::{cap_text, compact_single_line, OrchArtifact, OrchTask, OrchTaskStatus};

pub const MAX_SOURCE_TASKS: usize = 16;
const MAX_FOLLOWUP_ARTIFACT_EXCERPT_CHARS: usize = 14_000;
const MAX_FOLLOWUP_QUOTED_ARTIFACTS: usize = 4;
const MAX_SUBTHREAD_SUMMARY_CHARS: usize = 2_000;
const MAX_SUBTHREAD_EXCERPT_CHARS: usize = 6_000;
const MAX_SUBTHREAD_QUOTED_ARTIFACTS: usize = 4;

pub struct SourceArtifactItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub location: Option<String>,
    pub excerpt: Option<String>,
}

pub struct SourceSubthreadContext {
    pub task: OrchTask,
    pub artifacts: Vec<SourceArtifactItem>,
}

pub struct SourceThreadContext {
    pub task: OrchTask,
    pub artifacts: Vec<SourceArtifactItem>,
    pub subthreads: Vec<SourceSubthreadContext>,
}

pub fn lookup_task_by_ref(db: &Database, raw: &str) -> Result<Option<OrchTask>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(task) = store::get_task(db, trimmed)? {
        return Ok(Some(task));
    }
    store::find_task_by_internal_ticket_id(db, trimmed)
}

pub fn resolve_source_task_ids(db: &Database, raw_ids: &[String]) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut resolved = Vec::new();
    for raw in raw_ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(task) = lookup_task_by_ref(db, trimmed)? else {
            return Err(format!("Source thread '{trimmed}' not found"));
        };
        if seen.insert(task.id.clone()) {
            resolved.push(task.id);
            if resolved.len() >= MAX_SOURCE_TASKS {
                break;
            }
        }
    }
    Ok(resolved)
}

pub fn is_readable_source(caller: &OrchTask, target: &OrchTask) -> bool {
    if target.id == caller.id {
        return true;
    }
    if target.parent_task_id.as_deref() == Some(caller.id.as_str()) {
        return true;
    }
    if caller.source_task_ids.iter().any(|id| id == &target.id) {
        return true;
    }
    target
        .parent_task_id
        .as_deref()
        .is_some_and(|pid| caller.source_task_ids.iter().any(|id| id == pid))
}

pub fn resolve_readable_source(
    db: &Database,
    caller: &OrchTask,
    target_ref: &str,
) -> Result<OrchTask, String> {
    let trimmed = target_ref.trim();
    if trimmed.is_empty() {
        return Err("Missing required string argument 'source_task_id'".to_string());
    }
    let Some(target) = lookup_task_by_ref(db, trimmed)? else {
        return Err(format!("Source thread '{trimmed}' not found"));
    };
    if !is_readable_source(caller, &target) {
        return Err(format!(
            "'{trimmed}' is not a linked source thread or sub-thread of this thread"
        ));
    }
    Ok(target)
}

fn hydrate_artifact_json(
    state: &AppState,
    owner: &OrchTask,
    artifact: &OrchArtifact,
) -> Value {
    let resolved_content = match (&artifact.content, &artifact.path) {
        (Some(content), _) => Some(content.clone()),
        (None, Some(path)) => read_artifact_text(state, owner, artifact, path)
            .ok()
            .map(|r| r.content),
        (None, None) => None,
    };
    json!({
        "id": artifact.id,
        "task_id": artifact.task_id,
        "kind": artifact.kind,
        "title": artifact.title,
        "path": artifact.path,
        "content": resolved_content,
        "version": artifact.version,
        "updated_at": artifact.updated_at,
        "metadata": artifact.metadata,
    })
}

pub fn read_source_payload(
    state: &AppState,
    caller: &OrchTask,
    source_ref: &str,
    artifact_id: Option<&str>,
    include_subthreads: bool,
) -> Result<Value, String> {
    let target = resolve_readable_source(&state.db, caller, source_ref)?;
    let direct_artifacts = store::list_artifacts(&state.db, Some(&target.id))?;
    let subthreads = if include_subthreads {
        store::list_subthreads(&state.db, &target.id)?
            .into_iter()
            .filter(|sub| sub.status != OrchTaskStatus::Cancelled)
            .collect()
    } else {
        Vec::new()
    };

    if let Some(aid) = artifact_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(art) = direct_artifacts.iter().find(|a| a.id == aid) {
            return Ok(json!({
                "task": {
                    "id": target.id,
                    "title": target.title,
                    "status": target.status.as_str(),
                },
                "artifact": hydrate_artifact_json(state, &target, art),
            }));
        }
        for sub in &subthreads {
            let sub_arts = store::list_artifacts(&state.db, Some(&sub.id))?;
            if let Some(art) = sub_arts.iter().find(|a| a.id == aid) {
                return Ok(json!({
                    "task": {
                        "id": sub.id,
                        "title": sub.title,
                        "status": sub.status.as_str(),
                        "parent_task_id": sub.parent_task_id,
                    },
                    "artifact": hydrate_artifact_json(state, sub, art),
                }));
            }
        }
        return Err(format!(
            "Artifact '{aid}' not found on source thread '{}'",
            target.id
        ));
    }

    let last_reply = store::list_task_messages(&state.db, &target.id)?
        .into_iter()
        .rev()
        .find(|m| m.role == "assistant")
        .map(|m| m.content);

    let artifacts_json: Vec<Value> = direct_artifacts
        .iter()
        .map(|art| hydrate_artifact_json(state, &target, art))
        .collect();

    let mut subthreads_json = Vec::with_capacity(subthreads.len());
    for sub in &subthreads {
        let sub_arts = store::list_artifacts(&state.db, Some(&sub.id))?;
        let manifest: Vec<Value> = sub_arts
            .iter()
            .map(|a| {
                json!({
                    "id": a.id,
                    "kind": a.kind,
                    "title": a.title,
                    "path": a.path,
                    "version": a.version,
                })
            })
            .collect();
        subthreads_json.push(json!({
            "id": sub.id,
            "title": sub.title,
            "status": sub.status.as_str(),
            "latest_summary": sub.latest_summary,
            "error": sub.error,
            "artifacts": manifest,
        }));
    }

    let prefixes = store::project_prefix_map(&state.db);
    let ticket_id = store::resolved_ticket_id(&target, &prefixes);

    Ok(json!({
        "task": {
            "id": target.id,
            "ticket_id": ticket_id,
            "title": target.title,
            "goal": target.goal,
            "status": target.status.as_str(),
            "project_id": target.project_id,
            "parent_task_id": target.parent_task_id,
            "latest_summary": target.latest_summary,
            "error": target.error,
        },
        "artifacts": artifacts_json,
        "subthreads": subthreads_json,
        "last_reply": last_reply,
    }))
}

fn collect_task_artifacts(
    state: &AppState,
    owner: &OrchTask,
    quote_limit_docs: usize,
    excerpt_cap: usize,
) -> Result<Vec<SourceArtifactItem>, String> {
    let artifacts = store::list_artifacts(&state.db, Some(&owner.id))?;
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, owner, &settings);
    let read_text = |art: &OrchArtifact| {
        match (&art.content, &art.path) {
            (Some(content), _) => Some(content.clone()),
            (None, Some(path)) => read_artifact_text(state, owner, art, path)
                .ok()
                .map(|r| r.content),
            (None, None) => None,
        }
        .filter(|text| !text.trim().is_empty())
        .map(|text| cap_text(&text, excerpt_cap))
    };

    let is_document = |kind: &str| matches!(kind, "doc" | "spec" | "mermaid");
    let has_documents = artifacts.iter().any(|a| is_document(&a.kind));
    let quote_limit = if has_documents {
        quote_limit_docs
    } else {
        usize::from(quote_limit_docs > 0)
    };
    let mut quoted = 0;
    Ok(artifacts
        .iter()
        .map(|art| {
            let eligible = quoted < quote_limit && (!has_documents || is_document(&art.kind));
            let excerpt = if eligible { read_text(art) } else { None };
            quoted += usize::from(excerpt.is_some());
            SourceArtifactItem {
                id: art.id.clone(),
                kind: art.kind.clone(),
                title: art.title.clone(),
                location: art.path.as_deref().map(|p| {
                    if p.contains("://") {
                        p.to_string()
                    } else {
                        workspace.join(p).to_string_lossy().into_owned()
                    }
                }),
                excerpt,
            }
        })
        .collect())
}

pub fn collect_source_context(
    state: &AppState,
    source: &OrchTask,
    only_subthread_ids: Option<&[String]>,
) -> Result<SourceThreadContext, String> {
    let artifacts = collect_task_artifacts(
        state,
        source,
        MAX_FOLLOWUP_QUOTED_ARTIFACTS,
        MAX_FOLLOWUP_ARTIFACT_EXCERPT_CHARS,
    )?;

    let filter_set: Option<HashSet<&str>> =
        only_subthread_ids.map(|ids| ids.iter().map(String::as_str).collect());
    let raw_subs = store::list_subthreads(&state.db, &source.id)?;
    let mut quoted_sub_docs = 0usize;
    let mut subthreads = Vec::new();
    for sub in raw_subs {
        if sub.status == OrchTaskStatus::Cancelled {
            continue;
        }
        if let Some(ref allowed) = filter_set {
            if !allowed.contains(sub.id.as_str()) {
                continue;
            }
        }
        let remaining_quotes = MAX_SUBTHREAD_QUOTED_ARTIFACTS.saturating_sub(quoted_sub_docs);
        let sub_artifacts = collect_task_artifacts(
            state,
            &sub,
            remaining_quotes.min(1),
            MAX_SUBTHREAD_EXCERPT_CHARS,
        )?;
        quoted_sub_docs += sub_artifacts.iter().filter(|a| a.excerpt.is_some()).count();
        subthreads.push(SourceSubthreadContext {
            task: sub,
            artifacts: sub_artifacts,
        });
    }

    Ok(SourceThreadContext {
        task: source.clone(),
        artifacts,
        subthreads,
    })
}

fn append_source_context_section(parts: &mut Vec<String>, ctx: &SourceThreadContext) {
    parts.push(String::new());
    parts.push(format!(
        "## Seeded Context from Audit Thread: \"{}\" (`{}`)",
        ctx.task.title, ctx.task.id
    ));
    if !ctx.task.latest_summary.trim().is_empty() {
        parts.push(String::new());
        parts.push("### Audit Summary".to_string());
        parts.push(ctx.task.latest_summary.trim().to_string());
    }
    for art in &ctx.artifacts {
        if let Some(excerpt) = art.excerpt.as_deref() {
            parts.push(String::new());
            parts.push(format!(
                "### Source Artifact ({}: {}, id: `{}`)",
                art.kind, art.title, art.id
            ));
            parts.push(excerpt.to_string());
        }
    }
    let unquoted: Vec<String> = ctx
        .artifacts
        .iter()
        .filter(|art| art.excerpt.is_none())
        .map(|art| match art.location.as_deref() {
            Some(location) => format!("- {}: {} (`{location}`) [id: `{}`]", art.kind, art.title, art.id),
            None => format!("- {}: {} [id: `{}`]", art.kind, art.title, art.id),
        })
        .collect();
    if !unquoted.is_empty() {
        parts.push(String::new());
        parts.push("### Other Artifacts on the Source Card".to_string());
        parts.extend(unquoted);
    }

    if !ctx.subthreads.is_empty() {
        parts.push(String::new());
        parts.push(format!(
            "### Source Sub-threads ({})",
            ctx.subthreads.len()
        ));
        for sub in &ctx.subthreads {
            parts.push(String::new());
            parts.push(format!(
                "#### {} (`{}`, status: {})",
                sub.task.title,
                sub.task.id,
                sub.task.status.as_str()
            ));
            if !sub.task.latest_summary.trim().is_empty() {
                parts.push(cap_text(
                    sub.task.latest_summary.trim(),
                    MAX_SUBTHREAD_SUMMARY_CHARS,
                ));
            }
            for art in &sub.artifacts {
                if let Some(excerpt) = art.excerpt.as_deref() {
                    parts.push(String::new());
                    parts.push(format!(
                        "**Artifact ({}: {}, id: `{}`):**",
                        art.kind, art.title, art.id
                    ));
                    parts.push(excerpt.to_string());
                } else {
                    match art.location.as_deref() {
                        Some(location) => parts.push(format!(
                            "- Artifact {}: {} (id: `{}`, path: `{location}`)",
                            art.kind, art.title, art.id
                        )),
                        None => parts.push(format!(
                            "- Artifact {}: {} (id: `{}`)",
                            art.kind, art.title, art.id
                        )),
                    }
                }
            }
        }
    }
}

pub fn build_inherited_context_prompt(
    state: &AppState,
    source_ids: &[String],
    requested_prompt: &str,
    start_in_plan_mode: bool,
) -> Result<String, String> {
    let mut parts = vec![requested_prompt.trim().to_string()];
    let mut loaded_any = false;
    let mut source_id_set: HashSet<String> = HashSet::new();
    let mut ordered_sources: Vec<OrchTask> = Vec::new();
    for raw_id in source_ids {
        if let Some(task) = store::get_task(&state.db, raw_id)? {
            if source_id_set.insert(task.id.clone()) {
                ordered_sources.push(task);
            }
        }
    }

    let mut sub_filter_by_parent: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for task in &ordered_sources {
        if let Some(ref pid) = task.parent_task_id {
            if source_id_set.contains(pid) {
                sub_filter_by_parent
                    .entry(pid.clone())
                    .or_default()
                    .push(task.id.clone());
            }
        }
    }

    for source in &ordered_sources {
        if let Some(ref pid) = source.parent_task_id {
            if source_id_set.contains(pid) {
                continue;
            }
        }
        let sub_filter = sub_filter_by_parent.get(&source.id).map(Vec::as_slice);
        let ctx = collect_source_context(state, source, sub_filter)?;
        append_source_context_section(&mut parts, &ctx);
        loaded_any = true;
    }

    if loaded_any {
        parts.push(String::new());
        parts.push(
            "Use `task_get_source(source_task_id: \"<id>\")` (or pass `artifact_id`) if you need full untruncated content or additional artifacts from any linked source thread or its sub-threads."
                .to_string(),
        );
    }

    if start_in_plan_mode {
        parts.push(String::new());
        parts.push("Start in Stage 1 (read-only — do NOT edit repository files yet). Produce a clear domain-first proposed Plan (`spec` artifact structured around Domain Boundaries, Data Contracts, and a compact 1–2 line Why / Mental model note in Overview) and pause via `task_request_decision` (`kind: \"plan\"`, setting `section_heading` on any discrete open questions in `questions[]`) so the user can walk through and approve the plan before implementation.".to_string());
    }

    Ok(parts.join("\n"))
}

pub fn build_inherited_sources_context_block(
    db: &Database,
    task: &OrchTask,
) -> Result<Option<String>, String> {
    if task.source_task_ids.is_empty() {
        return Ok(None);
    }
    let prefixes = store::project_prefix_map(db);
    let mut lines = Vec::new();
    for source_id in &task.source_task_ids {
        let Some(source) = store::get_task(db, source_id)? else {
            continue;
        };
        let title = compact_single_line(&source.title, 120);
        let ticket = store::resolved_ticket_id(&source, &prefixes)
            .map(|k| format!("[{k}] "))
            .unwrap_or_default();
        let subs: Vec<OrchTask> = store::list_subthreads(db, &source.id)?
            .into_iter()
            .filter(|s| s.status != OrchTaskStatus::Cancelled)
            .collect();
        if subs.is_empty() {
            lines.push(format!("- {ticket}“{title}” (`{}`)", source.id));
        } else {
            let sub_ids: Vec<String> = subs
                .iter()
                .map(|s| format!("`{}` ({})", s.id, compact_single_line(&s.title, 48)))
                .collect();
            lines.push(format!(
                "- {ticket}“{title}” (`{}`) — {} sub-thread(s): {}",
                source.id,
                subs.len(),
                sub_ids.join(", ")
            ));
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "### Inherited Source Threads\nThis thread was handed off from the following source research thread(s). Call `task_get_source` with any source or sub-thread ID below (and optional `artifact_id`) to read full summaries and artifacts without authorization errors:\n{}",
        lines.join("\n")
    )))
}
