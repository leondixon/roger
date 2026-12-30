use super::{now_rfc3339, opt_trimmed, MAX_ARTIFACT_CONTENT_CHARS, MAX_TITLE_CHARS};
use super::super::media_snapshot;
use super::super::types::{
    cap_text, coerce_markdown_mermaid_kind, normalize_artifact_kind, OrchArtifact,
    OrchArtifactRevision, OrchPlanEdit,
};
use crate::db::Database;
use rusqlite::{params, OptionalExtension, Row};
use serde_json::{json, Value};
use uuid::Uuid;

const ARTIFACT_COLS: &str =
    "id, task_id, decision_id, kind, title, path, content, version, updated_at, edited_by_user, metadata_json, created_at";


#[derive(Debug, Clone, Default)]
pub struct CreateOrchArtifactParams {
    pub task_id: String,
    pub decision_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub path: Option<String>,
    pub content: Option<String>,
    pub metadata: Option<Value>,
}


#[derive(Debug, Clone, Default)]
pub struct UpdateOrchArtifactParams {
    pub title: Option<String>,
    pub content: Option<String>,
    pub metadata: Option<Value>,
    pub author: String,
    pub summary: Option<String>,
    pub side_chat_id: Option<String>,
    pub content_edits: Vec<OrchPlanEdit>,
}


fn row_to_artifact(r: &Row<'_>) -> rusqlite::Result<OrchArtifact> {
    let created_at: String = r.get(11)?;
    let updated_raw: String = r.get(8)?;
    let updated_at = if updated_raw.trim().is_empty() {
        created_at.clone()
    } else {
        updated_raw
    };
    let edited_int: i64 = r.get(9)?;
    let metadata_json: String = r.get(10)?;
    let metadata: Value = serde_json::from_str(&metadata_json).unwrap_or_else(|_| json!({}));
    Ok(OrchArtifact {
        id: r.get(0)?,
        task_id: r.get(1)?,
        decision_id: r.get(2)?,
        kind: r.get(3)?,
        title: r.get(4)?,
        path: r.get(5)?,
        content: r.get(6)?,
        version: r.get::<_, i64>(7)?.max(1),
        updated_at,
        edited_by_user: edited_int != 0,
        metadata: if metadata.is_object() {
            metadata
        } else {
            json!({})
        },
        created_at,
    })
}


const ARTIFACT_REV_COLS: &str =
    "id, artifact_id, version, author, title, content, summary, side_chat_id, patch_json, created_at";

fn row_to_artifact_revision(r: &Row<'_>) -> rusqlite::Result<OrchArtifactRevision> {
    let patch_json: Option<String> = r.get(8)?;
    Ok(OrchArtifactRevision {
        id: r.get(0)?,
        artifact_id: r.get(1)?,
        version: r.get(2)?,
        author: r.get(3)?,
        title: r.get(4)?,
        content: r.get(5)?,
        summary: r.get(6)?,
        side_chat_id: r.get(7)?,
        content_edits: patch_json
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
        created_at: r.get(9)?,
    })
}


fn normalize_metadata_obj(raw: Option<Value>) -> Value {
    match raw {
        Some(v) if v.is_object() => v,
        _ => json!({}),
    }
}


fn cap_artifact_content(raw: Option<&str>) -> Option<String> {
    raw.map(|c| {
        if c.chars().count() > MAX_ARTIFACT_CONTENT_CHARS {
            c.chars().take(MAX_ARTIFACT_CONTENT_CHARS).collect::<String>()
        } else {
            c.to_string()
        }
    })
    .filter(|s| !s.is_empty())
}


pub fn create_artifact(db: &Database, p: CreateOrchArtifactParams) -> Result<OrchArtifact, String> {
    let kind = coerce_markdown_mermaid_kind(normalize_artifact_kind(&p.kind)?, p.content.as_deref());
    let title = cap_text(&p.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return Err("Artifact title cannot be empty".to_string());
    }
    let path = opt_trimmed(p.path.as_deref());
    let content = cap_artifact_content(p.content.as_deref());
    let metadata = normalize_metadata_obj(p.metadata);
    let metadata_json = serde_json::to_string(&metadata).map_err(|e| e.to_string())?;
    let decision_id = opt_trimmed(p.decision_id.as_deref());
    let id = format!("oart_{}", Uuid::new_v4());
    let rev_id = format!("orev_{}", Uuid::new_v4());
    let now = now_rfc3339();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifacts (id, task_id, decision_id, kind, title, path, content, version, updated_at, edited_by_user, metadata_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, 0, ?9, ?8)",
            params![id, p.task_id, decision_id, kind, title, path, content, now, metadata_json],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, created_at)
             VALUES (?1, ?2, 1, 'agent', ?3, ?4, 'Initial version', ?5)",
            params![rev_id, id, title, content, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    let artifact = OrchArtifact {
        id,
        task_id: p.task_id,
        decision_id,
        kind,
        title,
        path,
        content,
        version: 1,
        updated_at: now.clone(),
        edited_by_user: false,
        metadata,
        created_at: now,
    };
    media_snapshot::capture_or_warn(db, &artifact);
    Ok(artifact)
}


pub fn update_artifact(
    db: &Database,
    id: &str,
    patch: UpdateOrchArtifactParams,
) -> Result<Option<OrchArtifact>, String> {
    Ok(update_artifact_with_revision(db, id, patch)?.map(|(art, _)| art))
}

pub fn update_artifact_with_revision(
    db: &Database,
    id: &str,
    patch: UpdateOrchArtifactParams,
) -> Result<Option<(OrchArtifact, OrchArtifactRevision)>, String> {
    let Some(mut art) = get_artifact(db, id)? else {
        return Ok(None);
    };
    let prev_title = art.title.clone();
    let prev_content = art.content.clone();
    let prev_version = art.version.max(1);
    let prev_author = if art.edited_by_user { "user" } else { "agent" };
    let prev_created = art.updated_at.clone();

    if let Some(t) = patch.title {
        let capped = cap_text(&t, MAX_TITLE_CHARS);
        if capped.is_empty() {
            return Err("Artifact title cannot be empty".to_string());
        }
        art.title = capped;
    }
    if let Some(c) = patch.content {
        art.content = if c.chars().count() > MAX_ARTIFACT_CONTENT_CHARS {
            Some(c.chars().take(MAX_ARTIFACT_CONTENT_CHARS).collect::<String>())
        } else {
            Some(c)
        };
    }
    if let Some(meta) = patch.metadata {
        let mut meta = normalize_metadata_obj(Some(meta));
        if !meta["ref"].is_string() && art.metadata["ref"].is_string() {
            meta["ref"] = art.metadata["ref"].clone();
        }
        art.metadata = meta;
    }
    let author = match patch.author.trim().to_ascii_lowercase().as_str() {
        "user" => "user".to_string(),
        _ => "agent".to_string(),
    };
    let next_version = prev_version + 1;
    let now = now_rfc3339();
    art.version = next_version;
    art.updated_at = now.clone();
    art.edited_by_user = author == "user";

    let metadata_json = serde_json::to_string(&art.metadata).map_err(|e| e.to_string())?;
    let summary = opt_trimmed(patch.summary.as_deref()).map(|s| cap_text(&s, 240));
    let side_chat_id = opt_trimmed(patch.side_chat_id.as_deref());
    let patch_json = (!patch.content_edits.is_empty())
        .then(|| serde_json::to_string(&patch.content_edits))
        .transpose()
        .map_err(|e| e.to_string())?;
    let rev_id = format!("orev_{}", Uuid::new_v4());
    let backfill_rev_id = format!("orev_{}", Uuid::new_v4());

    db.with_conn(|conn| {
        let existing_rev_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM orch_artifact_revisions WHERE artifact_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if existing_rev_count == 0 {
            conn.execute(
                "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'Initial version', ?7)",
                params![
                    backfill_rev_id,
                    id,
                    prev_version,
                    prev_author,
                    prev_title,
                    prev_content,
                    prev_created
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "UPDATE orch_artifacts
             SET title = ?1, content = ?2, version = ?3, updated_at = ?4, edited_by_user = ?5, metadata_json = ?6
             WHERE id = ?7",
            params![
                art.title,
                art.content,
                art.version,
                art.updated_at,
                if art.edited_by_user { 1i64 } else { 0i64 },
                metadata_json,
                id
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, side_chat_id, patch_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                rev_id,
                id,
                art.version,
                author,
                art.title,
                art.content,
                summary,
                side_chat_id,
                patch_json,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    media_snapshot::capture_or_warn(db, &art);
    let revision = OrchArtifactRevision {
        id: rev_id,
        artifact_id: art.id.clone(),
        version: art.version,
        author,
        title: art.title.clone(),
        content: art.content.clone(),
        summary,
        side_chat_id,
        content_edits: patch.content_edits,
        created_at: now,
    };
    Ok(Some((art, revision)))
}


pub fn list_artifact_revisions(
    db: &Database,
    artifact_id: &str,
) -> Result<Vec<OrchArtifactRevision>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ARTIFACT_REV_COLS}
                 FROM orch_artifact_revisions
                 WHERE artifact_id = ?1
                 ORDER BY version DESC, created_at DESC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![artifact_id], row_to_artifact_revision)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn restore_artifact_revision(
    db: &Database,
    artifact_id: &str,
    target_version: i64,
) -> Result<Option<OrchArtifact>, String> {
    let target = db.with_conn(|conn| {
        conn.query_row(
            &format!(
                "SELECT {ARTIFACT_REV_COLS}
                 FROM orch_artifact_revisions
                 WHERE artifact_id = ?1 AND version = ?2
                 LIMIT 1"
            ),
            params![artifact_id, target_version],
            row_to_artifact_revision,
        )
        .optional()
        .map_err(|e| e.to_string())
    })?;
    let Some(rev) = target else {
        return Ok(None);
    };
    let label = rev
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Restored: {s}"))
        .unwrap_or_else(|| "Restored earlier commit".to_string());
    update_artifact(
        db,
        artifact_id,
        UpdateOrchArtifactParams {
            title: Some(rev.title),
            content: Some(rev.content.unwrap_or_default()),
            metadata: None,
            author: "user".to_string(),
            summary: Some(label),
            side_chat_id: None,
            content_edits: Vec::new(),
        },
    )
}


pub fn get_artifact(db: &Database, id: &str) -> Result<Option<OrchArtifact>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts WHERE id = ?1"
            ))
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![id], row_to_artifact)
            .map_err(|e| e.to_string())?;
        match rows.next() {
            Some(row) => row.map(Some).map_err(|e| e.to_string()),
            None => Ok(None),
        }
    })
}


pub fn list_artifacts(db: &Database, task_id: Option<&str>) -> Result<Vec<OrchArtifact>, String> {
    db.with_conn(|conn| {
        let mut stmt = if task_id.is_some() {
            conn.prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts WHERE task_id = ?1 ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        } else {
            conn.prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        };
        let rows = if let Some(tid) = task_id {
            stmt.query_map(params![tid], row_to_artifact)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            stmt.query_map([], row_to_artifact)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        Ok(rows)
    })
}

