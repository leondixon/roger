use super::fixtures::spawn_test_server;
use super::super::*;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::coordination::state::AppState;
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use uuid::Uuid;

#[tokio::test]
async fn mockup_artifact_preview_serves_isolated_html_with_scoped_auth() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-mockup-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let agents = AgentRegistry::open(&tmp).unwrap();
    let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
    let auth_secret = "master-secret-do-not-leak";
    let app = crate::build_app(state.clone(), std::sync::Arc::new(auth_secret.to_string()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Prototype interactive tabs".into(),
            goal: "Render clickable HTML mockup".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: Some(tmp.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let inline_html = "<!doctype html><button onclick=\"window.clicked=true\">Tab</button>";
    let inline_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "mockup".into(),
            title: "Inline Prototype".into(),
            path: None,
            content: Some(inline_html.into()),
            metadata: None,
        },
    )
    .unwrap();

    let file_html = "<!doctype html><script>document.body.dataset.ok='1'</script>";
    std::fs::write(tmp.join("proto.html"), file_html).unwrap();
    let file_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "mockup".into(),
            title: "File Prototype".into(),
            path: Some("proto.html".into()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();

    let doc_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "Notes".into(),
            path: None,
            content: Some("# Notes".into()),
            metadata: None,
        },
    )
    .unwrap();

    // 1. Unauthenticated request is rejected
    let unauth = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/preview", inline_art.id))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Scoped preview token (?pt=...) succeeds for its exact artifact and serves interactive CSP
    let inline_pt = crate::compute_artifact_preview_token(auth_secret, &inline_art.id);
    assert!(!inline_pt.contains(auth_secret));
    let ok_resp = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview?pt={inline_pt}",
            inline_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp.headers().get("content-type").unwrap(),
        "text/html; charset=utf-8"
    );
    assert_eq!(
        ok_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(ok_resp.headers().get("cache-control").unwrap(), "no-store");
    let csp = ok_resp
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("sandbox allow-scripts"), "csp={csp}");
    assert!(!csp.contains("allow-same-origin"), "csp={csp}");
    assert!(csp.contains("script-src 'unsafe-inline'"), "csp={csp}");
    assert!(csp.contains("connect-src 'none'"), "csp={csp}");
    let inline_body = ok_resp.text().await.unwrap();
    assert!(inline_body.contains(inline_html), "body missing inline html");
    assert!(
        inline_body.contains("data-roger-design-bridge"),
        "body missing design bridge script"
    );

    // 3. Scoped preview token cannot open another artifact or other API routes
    let wrong_art = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview?pt={inline_pt}",
            file_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_art.status(), StatusCode::UNAUTHORIZED);

    let other_route = client
        .get(format!("{base}/api/orchestrator?pt={inline_pt}"))
        .send()
        .await
        .unwrap();
    assert_eq!(other_route.status(), StatusCode::UNAUTHORIZED);

    // 4. File-backed mockup preview works with its own scoped token
    let file_pt = crate::compute_artifact_preview_token(auth_secret, &file_art.id);
    let file_resp = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview?pt={file_pt}",
            file_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(file_resp.status(), StatusCode::OK);
    let file_body = file_resp.text().await.unwrap();
    assert!(file_body.contains(file_html), "body missing file html");
    assert!(
        file_body.contains("data-roger-design-bridge"),
        "body missing design bridge script"
    );

    // 5. Non-mockup artifacts are rejected with 400 Bad Request
    let doc_pt = crate::compute_artifact_preview_token(auth_secret, &doc_art.id);
    let doc_resp = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview?pt={doc_pt}",
            doc_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(doc_resp.status(), StatusCode::BAD_REQUEST);

    // 6. Missing artifact returns 404 Not Found
    let missing_pt = crate::compute_artifact_preview_token(auth_secret, "oart_missing");
    let missing_resp = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/oart_missing/preview?pt={missing_pt}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn mockup_published_by_path_stays_viewable_after_its_folder_is_removed() {
    let (base, state, tmp) = spawn_test_server().await;
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("card.html"), "<p>the mockup</p>").unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Mock".into(),
            goal: "Draw it".into(),
            worktree_path: Some(worktree.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let mockup = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "mockup".into(),
            title: "Card".into(),
            path: Some("card.html".into()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();
    std::fs::remove_dir_all(&worktree).unwrap();

    let page = reqwest::get(format!(
        "{base}/api/orchestrator/artifacts/{}/preview",
        mockup.id
    ))
    .await
    .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.text().await.unwrap().contains("<p>the mockup</p>"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn image_artifact_stays_viewable_after_its_folder_is_removed() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let worktree = tmp.join("Application Support").join("wt");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("shot one.png"), b"png-bytes").unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "QA".into(),
            goal: "Capture it".into(),
            worktree_path: Some(worktree.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let publish = |path: String| {
        store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "image".into(),
                title: "Screenshot".into(),
                path: Some(path),
                content: None,
                metadata: None,
            },
        )
        .unwrap()
    };
    let absolute = publish(worktree.join("shot one.png").to_string_lossy().to_string());
    let relative = publish("shot one.png".into());
    let uncopied = publish("late.png".into());
    std::fs::write(worktree.join("late.png"), b"png-bytes").unwrap();
    super::super::media_snapshot::backfill(&state.db);

    std::fs::remove_dir_all(&worktree).unwrap();

    for artifact in [&absolute, &relative, &uncopied] {
        for route in ["media", "download"] {
            let resp = client
                .get(format!("{base}/api/orchestrator/artifacts/{}/{route}", artifact.id))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{route}");
            assert_eq!(resp.bytes().await.unwrap().as_ref(), b"png-bytes");
        }
    }

    assert!(store::delete_task(&state.db, &task.id).unwrap());
    assert!(!state.db.artifact_media_dir.join(&absolute.id).exists());
}

fn create_file_test_task(
    state: &AppState,
    project: &std::path::Path,
    worktree: Option<&std::path::Path>,
) -> OrchTask {
    let project = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "files".into(),
            description: String::new(),
            path: Some(project.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Publish files".into(),
            goal: "Show them".into(),
            project_id: Some(project.id),
            worktree_path: worktree.map(|p| p.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap()
}

fn publish_file(state: &AppState, task: &OrchTask, kind: &str, path: &str) -> super::super::types::OrchArtifact {
    store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: kind.into(),
            title: "Published file".into(),
            path: Some(path.to_string()),
            content: None,
            metadata: None,
        },
    )
    .unwrap()
}

async fn get_artifact_route(base: &str, id: &str, route: &str) -> (StatusCode, String) {
    let resp = reqwest::get(format!("{base}/api/orchestrator/artifacts/{id}/{route}"))
        .await
        .unwrap();
    (resp.status(), resp.text().await.unwrap())
}

#[tokio::test]
async fn mockup_outside_the_thread_folder_opens() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let file = tmp.join("orbit.html");
    std::fs::write(&file, "<body>orbit mock</body>").unwrap();
    let task = create_file_test_task(&state, &repo, None);
    let mockup = publish_file(&state, &task, "mockup", &file.to_string_lossy());

    let (status, html) = get_artifact_route(&base, &mockup.id, "preview").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("orbit mock"));
}

#[tokio::test]
async fn mockup_still_opens_after_its_file_is_deleted() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    let scratch = tmp.join("scratch");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&scratch).unwrap();
    let file = scratch.join("orbit.html").to_string_lossy().to_string();
    let task = create_file_test_task(&state, &repo, None);
    let uncopied = publish_file(&state, &task, "mockup", &file);
    std::fs::write(&file, "<body>orbit mock</body>").unwrap();
    let copied = publish_file(&state, &task, "mockup", &file);
    super::super::media_snapshot::backfill(&state.db);

    std::fs::remove_dir_all(&scratch).unwrap();

    for artifact in [&copied, &uncopied] {
        for route in ["preview", "content", "download"] {
            let (status, body) = get_artifact_route(&base, &artifact.id, route).await;
            assert_eq!(status, StatusCode::OK, "{route}: {body}");
            assert!(body.contains("orbit mock"), "{route}: {body}");
        }
    }
}

#[tokio::test]
async fn missing_artifact_file_gives_a_plain_message() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let task = create_file_test_task(&state, &repo, None);
    let gone = tmp.join("<b>gone.html").to_string_lossy().to_string();
    let mockup = publish_file(&state, &task, "mockup", &gone);

    let (status, page) = get_artifact_route(&base, &mockup.id, "preview").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(page.starts_with("<!doctype html>"), "{page}");
    assert!(page.contains("This file is no longer available"));
    assert!(!page.contains("<b>gone.html"));

    let (status, body) = get_artifact_route(&base, &mockup.id, "content").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("This file is no longer available"));
}

#[tokio::test]
async fn worktree_file_keeps_its_last_version_once_the_worktree_is_gone() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(repo.join("plan.md"), "main checkout plan").unwrap();
    std::fs::write(worktree.join("plan.md"), "first draft").unwrap();
    let task = create_file_test_task(&state, &repo, Some(&worktree));
    let plan = publish_file(&state, &task, "spec", "plan.md");

    std::fs::write(worktree.join("plan.md"), "final draft").unwrap();
    super::super::media_snapshot::refresh(&state.db, &task.id);
    std::fs::remove_dir_all(&worktree).unwrap();
    super::super::media_snapshot::refresh(&state.db, &task.id);

    let (status, body) = get_artifact_route(&base, &plan.id, "content").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("final draft"), "{body}");
    assert_eq!(
        super::super::decision_chat::resolve_primary_plan_markdown(&state, &task, "none").as_deref(),
        Some("final draft")
    );
}

#[tokio::test]
async fn sensitive_files_are_neither_opened_nor_copied() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join(".env"), "TOKEN=hunter2").unwrap();
    let outside = tmp.join("credentials.json");
    std::fs::write(&outside, "hunter2").unwrap();
    let disguised = tmp.join("mock.html");
    std::os::unix::fs::symlink(&outside, &disguised).unwrap();
    let task = create_file_test_task(&state, &repo, None);

    for path in [&outside, &disguised] {
        let art = publish_file(&state, &task, "mockup", &path.to_string_lossy());
        for route in ["preview", "content", "download"] {
            let (status, body) = get_artifact_route(&base, &art.id, route).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
            assert!(!body.contains("hunter2"));
        }
        assert!(!state.db.artifact_media_dir.join(&art.id).exists());
    }
    let in_repo = publish_file(&state, &task, "doc", ".env");
    assert!(!state.db.artifact_media_dir.join(&in_repo.id).exists());

    // The thread's file route takes any requested path, so it stays limited to the folder.
    let plain = tmp.join("notes.txt");
    std::fs::write(&plain, "outside").unwrap();
    let resp = reqwest::Client::new()
        .get(format!("{base}/api/orchestrator/tasks/{}/file", task.id))
        .query(&[("path", plain.to_string_lossy().to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn video_artifact_streams_ranges_and_is_never_decoded_as_text() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let video = tmp.join("walkthrough.mp4");
    std::fs::write(&video, b"0123456789ABCDEFGHIJ").unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Record walkthrough".into(),
            goal: "Show it".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let artifact = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "Walkthrough".into(),
            path: Some(video.to_string_lossy().to_string()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();
    let url = format!("{base}/api/orchestrator/artifacts/{}", artifact.id);

    let content: Value = client
        .get(format!("{url}/content"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(content["content"].is_null());
    assert!(content["disk_path"].as_str().is_some());

    let full = client.get(format!("{url}/media")).send().await.unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers().get("content-type").unwrap(), "video/mp4");
    assert_eq!(full.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(full.bytes().await.unwrap().len(), 20);

    let part = client
        .get(format!("{url}/media"))
        .header("Range", "bytes=4-9")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers().get("content-range").unwrap(), "bytes 4-9/20");
    assert_eq!(part.bytes().await.unwrap().as_ref(), b"456789");

    let past_end = client
        .get(format!("{url}/media"))
        .header("Range", "bytes=50-")
        .send()
        .await
        .unwrap();
    assert_eq!(past_end.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}

#[tokio::test]
async fn video_url_and_worktree_artifacts_survive_worktree_removal_and_stay_restricted() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let repo = tmp.join("repo");
    let worktree = tmp.join("Application Support").join("worktrees").join("10s-clip");
    let out_dir = worktree.join("films").join("duck-bar").join("out");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();

    let mp4_path = out_dir.join("duck-bar.mp4");
    let webm_path = out_dir.join("clip.webm");
    let mov_path = out_dir.join("clip with space.mov");
    let mp4_bytes = b"MP4-0123456789-ABCDEFGHIJ";
    let webm_bytes = b"WEBM-9876543210";
    let mov_bytes = b"MOV-XYZ123456";
    std::fs::write(&mp4_path, mp4_bytes).unwrap();
    std::fs::write(&webm_path, webm_bytes).unwrap();
    std::fs::write(&mov_path, mov_bytes).unwrap();
    std::fs::write(worktree.join("notes.txt"), b"not a video").unwrap();

    let task = create_file_test_task(&state, &repo, Some(&worktree));
    let url_mp4 = publish_file(&state, &task, "url", &mp4_path.to_string_lossy());
    let kind_webm = publish_file(&state, &task, "video", "films/duck-bar/out/clip.webm");
    let file_uri_mov = publish_file(
        &state,
        &task,
        "url",
        &format!(
            "file://{}",
            mov_path.to_string_lossy().replace(' ', "%20")
        ),
    );
    let remote_mp4 = publish_file(&state, &task, "url", "https://example.com/clip.mp4");
    let traversal = publish_file(&state, &task, "url", "../outside.mp4");
    let text_file = publish_file(&state, &task, "doc", "notes.txt");

    let dl_remote = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/download", remote_mp4.id))
        .send()
        .await
        .unwrap();
    assert_eq!(dl_remote.status(), StatusCode::OK);
    assert_eq!(dl_remote.bytes().await.unwrap().as_ref(), b"https://example.com/clip.mp4");

    let remote_media = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/media", remote_mp4.id))
        .send()
        .await
        .unwrap();
    assert_eq!(remote_media.status(), StatusCode::BAD_REQUEST);

    let traversal_media = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/media", traversal.id))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal_media.status(), StatusCode::FORBIDDEN);

    let non_media = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/media", text_file.id))
        .send()
        .await
        .unwrap();
    assert_eq!(non_media.status(), StatusCode::BAD_REQUEST);

    super::super::media_snapshot::refresh(&state.db, &task.id);
    std::fs::remove_dir_all(&worktree).unwrap();

    for (artifact, expected_mime, expected_bytes) in [
        (&url_mp4, "video/mp4", mp4_bytes.as_slice()),
        (&kind_webm, "video/webm", webm_bytes.as_slice()),
        (&file_uri_mov, "video/quicktime", mov_bytes.as_slice()),
    ] {
        let media_url = format!("{base}/api/orchestrator/artifacts/{}/media", artifact.id);
        let full = client.get(&media_url).send().await.unwrap();
        assert_eq!(full.status(), StatusCode::OK, "{}", artifact.id);
        assert_eq!(full.headers().get("content-type").unwrap(), expected_mime);
        assert_eq!(full.headers().get("accept-ranges").unwrap(), "bytes");
        assert_eq!(full.bytes().await.unwrap().as_ref(), expected_bytes);

        let range = client
            .get(&media_url)
            .header("Range", "bytes=2-7")
            .send()
            .await
            .unwrap();
        assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range.headers().get("content-range").unwrap(),
            &format!("bytes 2-7/{}", expected_bytes.len())
        );
        assert_eq!(range.bytes().await.unwrap().as_ref(), &expected_bytes[2..=7]);

        let dl = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/download", artifact.id))
            .send()
            .await
            .unwrap();
        assert_eq!(dl.status(), StatusCode::OK);
        assert_eq!(dl.bytes().await.unwrap().as_ref(), expected_bytes);
    }
}

#[tokio::test]
async fn shell_script_artifact_content_and_run_terminal_endpoints() {
    use base64::Engine as _;

    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo");
    let scratch_dir = tmp.join("external-scratch");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::create_dir_all(&scratch_dir).unwrap();

    let scratch_script = scratch_dir.join("set-staging-keys.sh");
    std::fs::write(
        &scratch_script,
        "#!/usr/bin/env bash\nset -euo pipefail\necho \"CWD=$(pwd)\"\necho \"✓ Updated staging\"\n",
    )
    .unwrap();

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "monorepo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Finish staging deploy".into(),
            goal: "Run keys script".into(),
            project_id: Some(proj.id.clone()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. File-backed .sh artifact stored outside repo workspace (e.g. brain/scratch/*.sh)
    let scratch_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "set-staging-keys.sh".into(),
            path: Some(scratch_script.to_string_lossy().to_string()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();

    let content_resp: Value = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/content",
            scratch_art.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(content_resp["content"]
        .as_str()
        .unwrap()
        .contains("Updated staging"));
    assert!(content_resp["disk_path"].as_str().is_some());

    // Run file-backed .sh artifact -> executes in task workspace (fallback when Helium skipped in test)
    let run_resp = client
        .post(format!(
            "{base}/api/orchestrator/artifacts/{}/run-terminal",
            scratch_art.id
        ))
        .json(&json!({ "cols": 80, "rows": 24 }))
        .send()
        .await
        .unwrap();
    assert_eq!(run_resp.status(), StatusCode::CREATED);
    let run_json: Value = run_resp.json().await.unwrap();
    let sid = run_json["session"]["id"].as_str().unwrap().to_string();
    assert_eq!(run_json["cwd_source"], "workspace");
    assert_eq!(run_json["interpreter"], "bash");

    let mut saw_clean_exit = false;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if let Some(buf) = state.terminals.get_buffer(&sid).await {
            let text = String::from_utf8_lossy(
                &base64::engine::general_purpose::STANDARD
                    .decode(&buf.data_b64)
                    .unwrap_or_default(),
            )
            .to_string();
            if buf.status == "exited"
                && buf.exit_code == Some(0)
                && text.contains("Updated staging")
                && text.contains("repo")
            {
                saw_clean_exit = true;
                break;
            }
        }
    }
    assert!(saw_clean_exit, "expected scratch .sh artifact to run in repo workspace and exit 0");

    // 2. Content-only .sh artifact with no file path
    let inline_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "inline-helper".into(),
            path: None,
            content: Some("#!/bin/sh\necho INLINE_SCRIPT_OK\n".into()),
            metadata: None,
        },
    )
    .unwrap();

    let inline_run = client
        .post(format!(
            "{base}/api/orchestrator/artifacts/{}/run-terminal",
            inline_art.id
        ))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(inline_run.status(), StatusCode::CREATED);
    let inline_json: Value = inline_run.json().await.unwrap();
    let inline_sid = inline_json["session"]["id"].as_str().unwrap().to_string();
    assert_eq!(inline_json["interpreter"], "sh");

    let mut saw_inline_ok = false;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if let Some(buf) = state.terminals.get_buffer(&inline_sid).await {
            let text = String::from_utf8_lossy(
                &base64::engine::general_purpose::STANDARD
                    .decode(&buf.data_b64)
                    .unwrap_or_default(),
            )
            .to_string();
            if buf.status == "exited"
                && buf.exit_code == Some(0)
                && text.contains("INLINE_SCRIPT_OK")
            {
                saw_inline_ok = true;
                break;
            }
        }
    }
    assert!(saw_inline_ok, "expected content-only script artifact to execute and exit 0");

    // 3. Non-shell markdown artifact must be rejected with 400 Bad Request
    let md_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "spec".into(),
            title: "architecture.md".into(),
            path: None,
            content: Some("# Architecture\nNot a shell script.".into()),
            metadata: None,
        },
    )
    .unwrap();
    let bad_run = client
        .post(format!(
            "{base}/api/orchestrator/artifacts/{}/run-terminal",
            md_art.id
        ))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_run.status(), StatusCode::BAD_REQUEST);

    // 4. Sensitive system paths on artifacts are blocked with 403 Forbidden
    let sensitive_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "passwd.sh".into(),
            path: Some("/etc/passwd".into()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();
    let blocked = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/content",
            sensitive_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);

    // 5. Helium JSON cwd response parser handles plain and fenced JSON
    assert_eq!(
        artifacts::parse_helium_cwd_response(r#"{"cwd": "/tmp/my-repo"}"#).as_deref(),
        Some("/tmp/my-repo")
    );
    assert_eq!(
        artifacts::parse_helium_cwd_response("```json\n{\"cwd\":\"/tmp/sub\"}\n```").as_deref(),
        Some("/tmp/sub")
    );
    assert_eq!(artifacts::parse_helium_cwd_response("not json"), None);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn artifact_download_returns_the_bytes_the_viewer_shows() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\xff";
    let image = tmp.join("shot.png");
    let video = tmp.join("demo.mp4");
    std::fs::write(&image, png).unwrap();
    std::fs::write(&video, b"\x00\x01video").unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Save artifacts".into(),
            goal: "Download".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let image_path = image.to_string_lossy().to_string();
    let video_path = video.to_string_lossy().to_string();
    type ArtifactDownloadCase<'a> = (
        &'a str,
        Option<String>,
        Option<&'a str>,
        StatusCode,
        &'a [u8],
    );
    let cases: Vec<ArtifactDownloadCase<'_>> = vec![
        ("image", Some(image_path), None, StatusCode::OK, png),
        ("doc", Some(video_path), Some("A caption"), StatusCode::OK, b"\x00\x01video"),
        ("spec", Some("docs/missing.md".into()), Some("# Plan"), StatusCode::OK, b"# Plan"),
        ("image", None, Some("data:image/png;base64,aGk="), StatusCode::OK, b"hi"),
        ("url", Some("https://example.com/a".into()), None, StatusCode::OK, b"https://example.com/a"),
        ("image", None, Some("https://example.com/a.png"), StatusCode::BAD_REQUEST, b""),
        ("doc", Some("/etc/passwd".into()), None, StatusCode::FORBIDDEN, b""),
        ("diff", None, None, StatusCode::NOT_FOUND, b""),
    ];
    for (kind, path, content, status, body) in cases {
        let art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: kind.into(),
                title: "Artifact".into(),
                path: path.clone(),
                content: content.map(str::to_string),
                metadata: None,
            },
        )
        .unwrap();
        let response = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/download", art.id))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{kind} {path:?}");
        if status == StatusCode::OK {
            assert_eq!(response.bytes().await.unwrap().as_ref(), body, "{kind} {path:?}");
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn unified_artifact_editing_revisions_annotations_and_design_preview_work() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // 1. Kind normalization supports design & script (+ aliases)
    assert_eq!(super::super::types::normalize_artifact_kind("design").unwrap(), "design");
    assert_eq!(super::super::types::normalize_artifact_kind("video").unwrap(), "video");
    assert_eq!(super::super::types::normalize_artifact_kind("sh").unwrap(), "script");
    assert_eq!(super::super::types::normalize_artifact_kind("shell").unwrap(), "script");
    assert_eq!(super::super::types::normalize_artifact_kind("code").unwrap(), "script");
    assert_eq!(super::super::types::normalize_artifact_kind("mockup").unwrap(), "mockup");
    for kind in ["test_results", "test-results", "junit", "tests"] {
        assert_eq!(super::super::types::normalize_artifact_kind(kind).unwrap(), "test_results");
    }
    let coerce = |content| {
        super::super::types::coerce_markdown_mermaid_kind("mermaid".into(), Some(content))
    };
    assert_eq!(coerce("# Event Reference\n\n| a |"), "doc");
    assert_eq!(coerce("---\ntitle: x\n---\n## Notes"), "doc");
    assert_eq!(coerce("%% note\nflowchart TD\n  A -->"), "mermaid");
    assert_eq!(coerce("flowchrt TD\n  A --> B"), "mermaid");

    // 2. Create project + task pointing at tmp workspace
    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "artifacts-test".into(),
            description: String::new(),
            path: Some(tmp.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(false),
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Unified Artifacts Task".into(),
            goal: "Test editing & design canvas".into(),
            project_id: Some(proj.id.clone()),
            branch: Some("main".into()),
            base_branch: Some("main".into()),
            worktree_path: Some(tmp.to_string_lossy().to_string()),
            agent_id: "agy".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    // 3. Create decision + path-backed spec artifact (auto-records v1 revision)
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Plan Artifact Editing".into(),
            question: "Approve?".into(),
            summary: "Test plan".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();
    std::fs::write(tmp.join("plan.md"), "# Plan v1\nOriginal scope.\n").unwrap();
    let spec_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: Some(decision.id.clone()),
            kind: "spec".into(),
            title: "Editable Plan".into(),
            path: Some("plan.md".into()),
            content: Some("# Plan v1\nOriginal scope.\n".into()),
            metadata: None,
        },
    )
    .unwrap();
    assert_eq!(spec_art.version, 1);
    assert!(!spec_art.edited_by_user);

    // 4. PATCH updates artifact -> v2, edited_by_user=true, syncs file, emits ArtifactUpdated
    let mut rx = state.orchestrator.subscribe();
    let patch_resp = client
        .patch(format!("{base}/api/orchestrator/artifacts/{}", spec_art.id))
        .json(&json!({
            "content": "# Plan v2\nUpdated by user.\n",
            "summary": "Tweaked scope",
            "sync_to_file": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), StatusCode::OK);
    let patch_json: Value = patch_resp.json().await.unwrap();
    assert_eq!(patch_json["artifact"]["version"], 2);
    assert_eq!(patch_json["artifact"]["edited_by_user"], true);
    assert_eq!(patch_json["file_synced"], true);
    assert_eq!(
        std::fs::read_to_string(tmp.join("plan.md")).unwrap(),
        "# Plan v2\nUpdated by user.\n"
    );
    let mut saw_updated_event = false;
    while let Ok(ev) = rx.try_recv() {
        if let super::super::types::OrchEvent::ArtifactUpdated { artifact, .. } = ev {
            if artifact.id == spec_art.id && artifact.version == 2 {
                saw_updated_event = true;
            }
        }
    }
    assert!(saw_updated_event, "expected ArtifactUpdated event");

    // 5. Path traversal write is strictly rejected
    let traversal = super::super::workspace_files::write_safe_workspace_text(&tmp, "../escape.md", "nope");
    assert!(matches!(traversal, Err(super::super::workspace_files::SafeFileError::Forbidden(_))));

    // 6. Revisions list & restore v1 -> v3
    let revs_json: Value = client
        .get(format!("{base}/api/orchestrator/artifacts/{}/revisions", spec_art.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let revs = revs_json["revisions"].as_array().unwrap();
    assert_eq!(revs.len(), 2);
    assert_eq!(revs[0]["version"], 2);
    assert_eq!(revs[1]["version"], 1);

    let restored: super::super::types::OrchArtifact = client
        .post(format!(
            "{base}/api/orchestrator/artifacts/{}/revisions/1/restore",
            spec_art.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restored.version, 3);
    assert!(restored.edited_by_user);
    assert_eq!(restored.content.as_deref(), Some("# Plan v1\nOriginal scope.\n"));

    // 7. Annotations CRUD (text + spatial pin) & mark-sent
    let text_ann: super::super::types::OrchArtifactAnnotation = client
        .post(format!("{base}/api/orchestrator/artifacts/{}/annotations", spec_art.id))
        .json(&json!({
            "kind": "text",
            "body": "Clarify rollback step.",
            "quote": "Original scope.",
            "heading": "Plan v1"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(text_ann.status, "open");
    assert_eq!(text_ann.kind, "text");

    let design_bundle = json!({
        "title": "Demo Design",
        "variants": [
            { "id": "opt-a", "label": "Option A", "html": "<button id='cta'>Go</button>" },
            { "id": "opt-b", "label": "Option B", "html": "<section><h2>Split</h2></section>" }
        ]
    })
    .to_string();
    let design_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: Some(decision.id.clone()),
            kind: "design".into(),
            title: "Prototype Canvas".into(),
            path: None,
            content: Some(design_bundle),
            metadata: None,
        },
    )
    .unwrap();

    let pin_ann: super::super::types::OrchArtifactAnnotation = client
        .post(format!("{base}/api/orchestrator/artifacts/{}/annotations", design_art.id))
        .json(&json!({
            "kind": "pin",
            "body": "Make button amber",
            "variant_id": "opt-a",
            "selector": "#cta",
            "element_label": "Primary CTA",
            "x_pct": 42.5,
            "y_pct": 66.0,
            "viewport": "desktop"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pin_ann.kind, "pin");
    assert_eq!(pin_ann.variant_id.as_deref(), Some("opt-a"));

    let patched_pin: super::super::types::OrchArtifactAnnotation = client
        .patch(format!("{base}/api/orchestrator/annotations/{}", pin_ann.id))
        .json(&json!({ "body": "Make button indigo", "status": "open" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched_pin.body, "Make button indigo");

    // 8. Design preview renders JSON bundle as multi-variant templates + injects bridge + CSP
    let preview_resp = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview?nonce=testnonce123&variant=opt-a&mode=annotate",
            design_art.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(preview_resp.status(), StatusCode::OK);
    let csp = preview_resp
        .headers()
        .get(reqwest::header::CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(csp, super::super::artifacts::MOCKUP_PREVIEW_CSP);
    let preview_html = preview_resp.text().await.unwrap();
    assert!(preview_html.contains("data-roger-design-bridge"));
    assert!(preview_html.contains("data-variant=\"Option A\""));
    assert!(preview_html.contains("data-variant=\"Option B\""));
    assert!(preview_html.contains("testnonce123"));

    // 9. Plan approval context includes user-edited spec + open annotations and marks them sent
    let (approval_ctx, sent_groups, _) =
        super::super::artifacts::build_plan_approval_artifact_context(&state, &task.id, &decision.id);
    assert!(approval_ctx.contains("User-Edited Plan Spec (v3 — authoritative)"));
    assert!(approval_ctx.contains("Clarify rollback step."));
    assert!(approval_ctx.contains("Make button indigo"));
    assert!(!sent_groups.is_empty());

    let marked: Value = client
        .post(format!(
            "{base}/api/orchestrator/artifacts/{}/annotations/mark-sent",
            design_art.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(marked["annotations"][0]["status"], "sent");

    // Delete annotation
    let del_resp = client
        .delete(format!("{base}/api/orchestrator/annotations/{}", text_ann.id))
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);

    // 10. MCP task_publish_artifact updates in-place when artifact_id is provided
    let mcp_resp = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_publish_artifact",
                "arguments": {
                    "task_id": task.id,
                    "artifact_id": spec_art.id,
                    "kind": "spec",
                    "title": "Editable Plan",
                    "content": "# Plan v4\nAgent updated.\n",
                    "summary": "Agent addressed comments"
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_resp.status(), StatusCode::OK);
    let after_mcp = store::get_artifact(&state.db, &spec_art.id).unwrap().unwrap();
    assert_eq!(after_mcp.version, 4);
    assert!(!after_mcp.edited_by_user);
    assert_eq!(after_mcp.content.as_deref(), Some("# Plan v4\nAgent updated.\n"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn design_preview_injects_bridge_outside_template_and_script_body_tags() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Multi-variant template preview".into(),
            goal: "Verify bridge script stays outside template blocks".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let template_doc = r#"<template data-variant="Option A">
<!DOCTYPE html>
<html><head><style>body{background:#111;color:#eee}</style></head><body><div id="a">A</div></body></html>
</template>
<template data-variant="Option B">
<!DOCTYPE html>
<html><head><style>body{background:#111;color:#eee}</style></head><body><div id="b">B</div></body></html>
</template>"#;
    let template_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "design".into(),
            title: "Template variants".into(),
            path: None,
            content: Some(template_doc.into()),
            metadata: None,
        },
    )
    .unwrap();

    let template_preview = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview",
            template_art.id
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let last_template_close = template_preview.rfind("</template>").unwrap();
    let bridge_pos = template_preview
        .find("<script data-roger-design-bridge>")
        .unwrap();
    assert!(
        bridge_pos > last_template_close,
        "bridge script was injected inside a <template>: {template_preview}"
    );

    let tricky_doc = r#"<!DOCTYPE html><html><body>
<template data-variant="One"><html><body><p>One</p></body></html></template>
<script>const decoy = "</body>";</script>
<!-- </body> -->
<main>Real content</main>
</body></html>"#;
    let tricky_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "design".into(),
            title: "Decoy body tags".into(),
            path: None,
            content: Some(tricky_doc.into()),
            metadata: None,
        },
    )
    .unwrap();

    let tricky_preview = client
        .get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview",
            tricky_art.id
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let main_close = tricky_preview.find("</main>").unwrap();
    let outer_body_close = tricky_preview.rfind("</body>").unwrap();
    let tricky_bridge = tricky_preview
        .find("<script data-roger-design-bridge>")
        .unwrap();
    assert!(
        tricky_bridge > main_close && tricky_bridge < outer_body_close,
        "bridge script should sit right before outer </body>: {tricky_preview}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

