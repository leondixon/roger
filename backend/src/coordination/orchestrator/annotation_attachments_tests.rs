use super::lifecycle_tests::{fixture, within_deadline, Fixture};
use super::store::{
    self, CreateOrchAnnotationParams, CreateOrchArtifactParams, CreateOrchDecisionParams,
};
use super::types::{OrchArtifact, OrchTask};
use crate::db::Database;
use crate::models::Attachment;
use serde_json::{json, Value};

fn file(id: &str) -> Attachment {
    Attachment {
        id: id.to_string(),
        filename: format!("{id}.png"),
        original_name: "shot.png".to_string(),
        mime: "image/png".to_string(),
        size: 12,
        url: format!("/api/attachments/{id}.png"),
        is_image: true,
        created_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn ids(attachments: &[Attachment]) -> Vec<&str> {
    attachments.iter().map(|a| a.id.as_str()).collect()
}

fn spec(f: &Fixture, task: &OrchTask, decision_id: Option<String>) -> OrchArtifact {
    store::create_artifact(
        &f.state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id,
            kind: "spec".into(),
            title: "Plan".into(),
            path: None,
            content: Some("# Plan".into()),
            metadata: None,
        },
    )
    .unwrap()
}

fn comment(f: &Fixture, artifact: &OrchArtifact, body: &str, attachments: Vec<Attachment>) {
    store::create_artifact_annotation(
        &f.state.db,
        CreateOrchAnnotationParams {
            artifact_id: artifact.id.clone(),
            task_id: artifact.task_id.clone(),
            body: body.into(),
            attachments,
            ..Default::default()
        },
    )
    .unwrap();
}

async fn patch(f: &Fixture, path: &str, body: Value) -> (u16, Value) {
    let res = f
        .client
        .patch(format!("{}{path}", f.base))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap())
}

#[tokio::test]
async fn migrating_old_annotations_keeps_comments_with_no_files() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Old comments", None);
        let artifact = spec(&f, &task, None);
        comment(&f, &artifact, "Kept comment", vec![]);
        let data = f.tmp.join("data");
        rusqlite::Connection::open(data.join("clankers.db"))
            .unwrap()
            .execute(
                "ALTER TABLE orch_artifact_annotations DROP COLUMN attachments_json",
                [],
            )
            .unwrap();

        let reopened = Database::open(&data).unwrap();
        let comments = store::list_artifact_annotations(&reopened, &artifact.id).unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].body, "Kept comment");
        assert!(comments[0].attachments.is_empty());
    })
    .await;
}

#[tokio::test]
async fn comments_take_files_and_need_text_or_a_file() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Comment files", None);
        let artifact = spec(&f, &task, None);
        let create = format!("/api/orchestrator/artifacts/{}/annotations", artifact.id);

        let (status, body) = f.post(&create, Some(json!({ "body": "  " }))).await;
        assert_eq!(status, 400, "{body}");

        let (status, body) = f
            .post(&create, Some(json!({ "body": "", "attachments": [file("a")] })))
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["attachments"][0]["id"], "a");
        let update = format!(
            "/api/orchestrator/annotations/{}",
            body["id"].as_str().unwrap()
        );

        let (status, body) = patch(&f, &update, json!({ "status": "resolved" })).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["attachments"][0]["id"], "a");

        let (status, body) = patch(&f, &update, json!({ "attachments": [] })).await;
        assert_eq!(status, 400, "{body}");

        let (status, body) = patch(
            &f,
            &update,
            json!({ "body": "Now with text", "attachments": [] }),
        )
        .await;
        assert_eq!(status, 200, "{body}");

        let (status, body) = patch(&f, &update, json!({ "body": "" })).await;
        assert_eq!(status, 400, "{body}");

        let (status, body) = patch(
            &f,
            &update,
            json!({ "body": "", "attachments": [file("b")] }),
        )
        .await;
        assert_eq!(status, 200, "{body}");

        let stored = store::list_artifact_annotations(&f.state.db, &artifact.id).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].body, "");
        assert_eq!(ids(&stored[0].attachments), ["b"]);
    })
    .await;
}

#[tokio::test]
async fn plan_approval_sends_comment_files_once() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Approve with files", None);
        let decision = store::create_decision(
            &f.state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let artifact = spec(&f, &task, Some(decision.id.clone()));
        comment(&f, &artifact, "See this", vec![file("a"), file("b")]);
        comment(&f, &artifact, "", vec![file("b"), file("c")]);

        super::routes::resolve_decision_with_attachments(
            &f.state,
            &decision.id,
            "",
            None,
            Some("approve"),
            true,
            vec![file("a")],
            None,
            None,
        )
        .await
        .unwrap();

        let messages = store::list_task_messages(&f.state.db, &task.id).unwrap();
        let sent = messages
            .iter()
            .find(|m| m.content.contains("Plan approved for"))
            .unwrap();
        assert_eq!(ids(&sent.attachments), ["a", "b", "c"]);
        assert!(sent.content.contains("See this\n   Files: shot.png (a.png), shot.png (b.png)"));
        assert!(sent.content.contains("See attached files\n   Files: shot.png (b.png), shot.png (c.png)"));
    })
    .await;
}

#[tokio::test]
async fn editing_a_queued_message_keeps_or_replaces_its_files() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Queued files", None);
        let queued = store::enqueue_task_message(&f.state.db, &task.id, "Note", &[file("a")]).unwrap();
        let path = format!(
            "/api/orchestrator/tasks/{}/queued-messages/{}",
            task.id, queued.id
        );
        let current = || {
            store::get_queued_message(&f.state.db, &task.id, &queued.id)
                .unwrap()
                .unwrap()
        };

        let (status, body) = patch(&f, &path, json!({ "content": "Edited" })).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(ids(&current().attachments), ["a"]);

        let (status, body) = patch(
            &f,
            &path,
            json!({ "content": "", "attachments": [file("b")] }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(current().content, "");
        assert_eq!(ids(&current().attachments), ["b"]);

        let (status, body) = patch(&f, &path, json!({ "content": " ", "attachments": [] })).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(ids(&current().attachments), ["b"]);

        let (status, body) = patch(&f, &path, json!({ "content": "Text only", "attachments": [] })).await;
        assert_eq!(status, 200, "{body}");
        assert!(current().attachments.is_empty());
    })
    .await;
}
