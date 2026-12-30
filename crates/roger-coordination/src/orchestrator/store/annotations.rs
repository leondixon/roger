use super::{now_rfc3339, opt_trimmed};
use super::super::types::{
    cap_text, normalize_annotation_kind, normalize_annotation_status, OrchArtifactAnnotation,
};
use crate::db::Database;
use crate::models::Attachment;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

const MAX_ANNOTATION_BODY_CHARS: usize = 4_000;


const ANNOTATION_COLS: &str = "id, artifact_id, task_id, kind, status, body, quote, heading, line_start, line_end, variant_id, x_pct, y_pct, selector, element_label, viewport, created_at, updated_at, attachments_json";


#[derive(Debug, Clone, Default)]
pub struct CreateOrchAnnotationParams {
    pub artifact_id: String,
    pub task_id: String,
    pub kind: Option<String>,
    pub body: String,
    pub quote: Option<String>,
    pub heading: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub variant_id: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub selector: Option<String>,
    pub element_label: Option<String>,
    pub viewport: Option<String>,
    pub attachments: Vec<Attachment>,
}


#[derive(Debug, Clone, Default)]
pub struct UpdateOrchAnnotationParams {
    pub body: Option<String>,
    pub attachments: Option<Vec<Attachment>>,
    pub status: Option<String>,
}


fn row_to_annotation(r: &Row<'_>) -> rusqlite::Result<OrchArtifactAnnotation> {
    let attachments_json: String = r.get(18)?;
    Ok(OrchArtifactAnnotation {
        id: r.get(0)?,
        artifact_id: r.get(1)?,
        task_id: r.get(2)?,
        kind: r.get(3)?,
        status: r.get(4)?,
        body: r.get(5)?,
        quote: r.get(6)?,
        heading: r.get(7)?,
        line_start: r.get(8)?,
        line_end: r.get(9)?,
        variant_id: r.get(10)?,
        x_pct: r.get(11)?,
        y_pct: r.get(12)?,
        selector: r.get(13)?,
        element_label: r.get(14)?,
        viewport: r.get(15)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}


pub fn create_artifact_annotation(
    db: &Database,
    p: CreateOrchAnnotationParams,
) -> Result<OrchArtifactAnnotation, String> {
    let kind = normalize_annotation_kind(p.kind.as_deref())?;
    let body = cap_text(&p.body, MAX_ANNOTATION_BODY_CHARS);
    if body.is_empty() && p.attachments.is_empty() {
        return Err("Annotation body cannot be empty".to_string());
    }
    let quote = opt_trimmed(p.quote.as_deref()).map(|s| cap_text(&s, 1_200));
    let heading = opt_trimmed(p.heading.as_deref()).map(|s| cap_text(&s, 200));
    let variant_id = opt_trimmed(p.variant_id.as_deref()).map(|s| cap_text(&s, 120));
    let selector = opt_trimmed(p.selector.as_deref()).map(|s| cap_text(&s, 400));
    let element_label = opt_trimmed(p.element_label.as_deref()).map(|s| cap_text(&s, 200));
    let viewport = opt_trimmed(p.viewport.as_deref()).map(|s| cap_text(&s, 40));
    let x_pct = p.x_pct.map(|v| v.clamp(0.0, 100.0));
    let y_pct = p.y_pct.map(|v| v.clamp(0.0, 100.0));
    let id = format!("oann_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let attachments_json = serde_json::to_string(&p.attachments).map_err(|e| e.to_string())?;

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifact_annotations (id, artifact_id, task_id, kind, status, body, quote, heading, line_start, line_end, variant_id, x_pct, y_pct, selector, element_label, viewport, created_at, updated_at, attachments_json)
             VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16, ?17)",
            params![
                id,
                p.artifact_id,
                p.task_id,
                kind,
                body,
                quote,
                heading,
                p.line_start,
                p.line_end,
                variant_id,
                x_pct,
                y_pct,
                selector,
                element_label,
                viewport,
                now,
                attachments_json
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    Ok(OrchArtifactAnnotation {
        id,
        artifact_id: p.artifact_id,
        task_id: p.task_id,
        kind,
        status: "open".to_string(),
        body,
        quote,
        heading,
        line_start: p.line_start,
        line_end: p.line_end,
        variant_id,
        x_pct,
        y_pct,
        selector,
        element_label,
        viewport,
        attachments: p.attachments,
        created_at: now.clone(),
        updated_at: now,
    })
}


pub fn get_artifact_annotation(
    db: &Database,
    id: &str,
) -> Result<Option<OrchArtifactAnnotation>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {ANNOTATION_COLS} FROM orch_artifact_annotations WHERE id = ?1"),
            params![id],
            row_to_annotation,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


pub fn list_artifact_annotations(
    db: &Database,
    artifact_id: &str,
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ANNOTATION_COLS} FROM orch_artifact_annotations
                 WHERE artifact_id = ?1
                 ORDER BY created_at ASC, rowid ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![artifact_id], row_to_annotation)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn list_open_annotations_for_artifacts(
    db: &Database,
    artifact_ids: &[String],
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    if artifact_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for aid in artifact_ids {
        for ann in list_artifact_annotations(db, aid)? {
            if ann.status == "open" {
                out.push(ann);
            }
        }
    }
    Ok(out)
}


pub fn update_artifact_annotation(
    db: &Database,
    id: &str,
    patch: UpdateOrchAnnotationParams,
) -> Result<Option<OrchArtifactAnnotation>, String> {
    let Some(mut ann) = get_artifact_annotation(db, id)? else {
        return Ok(None);
    };
    if let Some(body) = patch.body {
        ann.body = cap_text(&body, MAX_ANNOTATION_BODY_CHARS);
    }
    if let Some(attachments) = patch.attachments {
        ann.attachments = attachments;
    }
    if ann.body.is_empty() && ann.attachments.is_empty() {
        return Err("Annotation body cannot be empty".to_string());
    }
    if let Some(status) = patch.status {
        ann.status = normalize_annotation_status(&status)?;
    }
    ann.updated_at = now_rfc3339();
    let attachments_json = serde_json::to_string(&ann.attachments).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_annotations SET body = ?1, status = ?2, updated_at = ?3, attachments_json = ?4 WHERE id = ?5",
            params![ann.body, ann.status, ann.updated_at, attachments_json, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    Ok(Some(ann))
}


pub fn delete_artifact_annotation(db: &Database, id: &str) -> Result<bool, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute(
                "DELETE FROM orch_artifact_annotations WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })
}


pub fn mark_artifact_annotations_sent(
    db: &Database,
    artifact_id: &str,
    ids: Option<&[String]>,
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    let now = now_rfc3339();
    db.with_conn(|conn| {
        match ids {
            Some(list) if !list.is_empty() => {
                for id in list {
                    conn.execute(
                        "UPDATE orch_artifact_annotations SET status = 'sent', updated_at = ?1
                         WHERE id = ?2 AND artifact_id = ?3 AND status = 'open'",
                        params![now, id, artifact_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            _ => {
                conn.execute(
                    "UPDATE orch_artifact_annotations SET status = 'sent', updated_at = ?1
                     WHERE artifact_id = ?2 AND status = 'open'",
                    params![now, artifact_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })?;
    list_artifact_annotations(db, artifact_id)
}

