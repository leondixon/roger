use super::{err_resp, map_safe_file_err, safe_file_err_parts};
use super::super::artifacts::{
    artifact_html, collect_script_cwd_candidates, edit_artifact, escape_html_text,
    infer_script_cwd_with_helium, local_artifact_file_path, prepare_design_preview_html,
    resolve_artifact_file, restore_artifact_revision, MOCKUP_PREVIEW_CSP,
};
use super::super::merging::resolve_task_primary_repo_dir;
use super::super::plan_change_summary::{self, ChangeSummaryError, ChangeSummaryRequest};
use super::super::runner::resolve_task_workspace;
use super::super::store;
use super::super::workspace_files::{
    decode_data_url, is_media_artifact_path, media_content_type, read_text_file,
    video_content_type, SafeFileError, MAX_ARTIFACT_DOWNLOAD_BYTES, MAX_FILE_READ_BYTES,
};
use crate::state::AppState;
#[cfg(feature = "desktop")]
use crate::sandbox;
use crate::workspace::file_range::stream_file_range;
use crate::workspace::terminal::{
    is_shell_script_artifact, resolve_script_interpreter, write_temp_shell_script,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path as FsPath, PathBuf};

#[derive(Debug, Deserialize, Default)]
pub(super) struct PreviewQuery {
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    /// Connects the preview to this running sandbox.
    #[serde(default)]
    sandbox: Option<String>,
}


#[derive(Debug, Deserialize, Default)]
pub(super) struct UpdateArtifactBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    sync_to_file: Option<bool>,
}


#[derive(Debug, Serialize)]
struct ArtifactContentResponse {
    path: String,
    display_path: String,
    content: Option<String>,
    truncated: bool,
    disk_path: Option<String>,
}


#[derive(Debug, Deserialize, Default)]
struct RunArtifactTerminalBody {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
    #[serde(default)]
    skip_helium: Option<bool>,
}


/// The preview loads in an iframe, which would show a JSON error as raw text.
fn preview_error_page(err: SafeFileError) -> Response {
    let (status, message) = safe_file_err_parts(err);
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><style>:root{{color-scheme:light dark}}body{{font:14px/1.5 system-ui,sans-serif;max-width:60ch;margin:48px auto;padding:0 24px;overflow-wrap:anywhere}}</style><p role=\"alert\">{}</p>",
        escape_html_text(&message)
    );
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, MOCKUP_PREVIEW_CSP),
        ],
        html,
    )
        .into_response()
}


pub(super) async fn api_get_artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(art)) => Json(art).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_update_artifact(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateArtifactBody>,
) -> Response {
    let should_sync = body.sync_to_file.unwrap_or(true);
    match edit_artifact(
        &state,
        &id,
        body.title,
        body.content,
        body.metadata,
        body.summary,
        should_sync,
    ) {
        Ok(result) => Json(json!({
            "artifact": result.artifact,
            "file_synced": result.file_synced,
            "file_sync_error": result.file_sync_error,
        }))
        .into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

pub(super) async fn api_list_artifact_revisions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::list_artifact_revisions(&state.db, &id) {
        Ok(revisions) => Json(json!({ "revisions": revisions })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_artifact_change_summary(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeSummaryRequest>,
) -> Response {
    match plan_change_summary::load_or_generate(&state, &id, body).await {
        Ok(summary) => Json(summary).into_response(),
        Err(error) => {
            let (status, code) = match &error {
                ChangeSummaryError::ArtifactNotFound => (StatusCode::NOT_FOUND, None),
                ChangeSummaryError::NoChanges => (StatusCode::BAD_REQUEST, None),
                ChangeSummaryError::NoModel => (StatusCode::CONFLICT, Some("no_model")),
                ChangeSummaryError::Failed(_) => (StatusCode::BAD_GATEWAY, Some("failed")),
                ChangeSummaryError::Storage(_) => (StatusCode::INTERNAL_SERVER_ERROR, None),
            };
            match code {
                Some(code) => {
                    (status, Json(json!({ "error": error.to_string(), "code": code }))).into_response()
                }
                None => err_resp(status, error.to_string()),
            }
        }
    }
}


pub(super) async fn api_restore_artifact_revision(
    State(state): State<AppState>,
    Path((id, version)): Path<(String, i64)>,
) -> Response {
    match restore_artifact_revision(&state, &id, version) {
        Ok(updated) => Json(updated).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

pub(super) async fn api_artifact_still(
    State(state): State<AppState>,
    Extension(signer): Extension<crate::access::PreviewSigner>,
    Path(id): Path<String>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if artifact.kind != "mockup" && artifact.kind != "design" {
        return err_resp(StatusCode::NOT_FOUND, "Only mockups and designs have a picture");
    }
    match super::super::stills::still(&state, &signer, &artifact).await {
        Ok(png) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            png,
        )
            .into_response(),
        Err(e) => map_safe_file_err(e),
    }
}


pub(super) async fn api_artifact_preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PreviewQuery>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if artifact.kind != "mockup" && artifact.kind != "design" {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only mockup and design artifacts support HTML preview",
        );
    }

    let raw_html = match artifact_html(&state, &artifact) {
        Ok(html) => html,
        Err(e) => return preview_error_page(e),
    };

    let html = prepare_design_preview_html(
        &raw_html,
        q.variant.as_deref(),
        q.nonce.as_deref(),
        q.mode.as_deref(),
    );
    let (html, csp) = match q.sandbox.as_deref() {
        None => (html, MOCKUP_PREVIEW_CSP.to_string()),
        #[cfg(feature = "desktop")]
        Some(sandbox_id) => match state.sandboxes.connection(sandbox_id, &id).await {
            Some(connection) => (
                sandbox::inject_client(&html, &connection),
                sandbox::content_security_policy(connection.port),
            ),
            None => {
                return err_resp(
                    StatusCode::CONFLICT,
                    "This sandbox is not running. Start it again.",
                )
            }
        },
        #[cfg(not(feature = "desktop"))]
        Some(_) => {
            return err_resp(
                StatusCode::CONFLICT,
                "Sandboxes are not available on this build.",
            )
        }
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::CONTENT_SECURITY_POLICY, csp.as_str()),
        ],
        html,
    )
        .into_response()
}


pub(super) async fn api_artifact_content(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let resolved_disk = artifact
        .path
        .as_deref()
        .and_then(|p| resolve_artifact_file(&state, &task, &artifact, p).ok());

    if let Some(content) = artifact.content.clone() {
        let display = resolved_disk
            .as_ref()
            .map(|(_, d)| d.clone())
            .or(artifact.path.clone())
            .unwrap_or_else(|| artifact.title.clone());
        return Json(ArtifactContentResponse {
            path: display.clone(),
            display_path: display,
            content: Some(content),
            truncated: false,
            disk_path: resolved_disk.map(|(p, _)| p.to_string_lossy().to_string()),
        })
        .into_response();
    }

    let Some(path) = artifact.path.as_deref() else {
        return err_resp(
            StatusCode::NOT_FOUND,
            "Artifact has no inline content or file path",
        );
    };
    let (resolved, display_path) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    // Video bytes are played from `/media`; decoding them as text only produces garbage.
    if video_content_type(&resolved).is_some() {
        return Json(ArtifactContentResponse {
            path: display_path.clone(),
            display_path,
            content: None,
            truncated: false,
            disk_path: Some(resolved.to_string_lossy().to_string()),
        })
        .into_response();
    }
    let file = match read_text_file(&resolved, display_path) {
        Ok(f) => f,
        Err(e) => return map_safe_file_err(e),
    };
    Json(ArtifactContentResponse {
        path: file.path,
        display_path: file.display_path,
        content: Some(file.content),
        truncated: file.truncated,
        disk_path: Some(resolved.to_string_lossy().to_string()),
    })
    .into_response()
}


pub(super) async fn api_artifact_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(path) = artifact.path.as_deref() else {
        return err_resp(StatusCode::NOT_FOUND, "Artifact has no media file");
    };
    let (resolved, _) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    let Some(mime) = media_content_type(&resolved) else {
        return err_resp(StatusCode::BAD_REQUEST, "Unsupported media extension");
    };
    let file = match tokio::fs::File::open(&resolved).await {
        Ok(f) => f,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to open media: {e}")),
    };
    let total_len = match file.metadata().await {
        Ok(meta) => meta.len(),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat media: {e}")),
    };
    let mut resp = match stream_file_range(file, total_len, &headers).await {
        Ok(resp) => resp,
        Err(early) => return early,
    };
    let hdrs = resp.headers_mut();
    hdrs.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
    hdrs.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    hdrs.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    // An SVG opened as a document could otherwise run agent-authored script on the backend origin.
    if mime == "image/svg+xml" {
        hdrs.insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
        );
    }
    resp
}


/// why: "Save" must write the exact bytes the viewer renders, chosen with the same precedence.
pub(super) async fn api_artifact_download(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let bytes_response = |bytes: Vec<u8>| {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response()
    };

    let path = artifact.path.as_deref();
    let content = artifact.content.as_deref();
    let local_media = path
        .and_then(local_artifact_file_path)
        .as_deref()
        .is_some_and(is_media_artifact_path);
    match artifact.kind.as_str() {
        "url" => {
            if !local_media {
                let text = [path, content].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
                if text.is_empty() {
                    return err_resp(StatusCode::NOT_FOUND, "Artifact has nothing to save");
                }
                return bytes_response(text.into_bytes());
            }
        }
        "image" | "video" => {
            let source = content.map(str::trim).unwrap_or_default();
            if source.starts_with("data:") {
                return match decode_data_url(source) {
                    Some(bytes) => bytes_response(bytes),
                    None => err_resp(StatusCode::BAD_REQUEST, "Invalid media data URL"),
                };
            }
            if source.starts_with("http://") || source.starts_with("https://") {
                return err_resp(StatusCode::BAD_REQUEST, "Remote media cannot be saved");
            }
        }
        _ => {
            if let Some(content) = content {
                if !local_media {
                    return bytes_response(content.as_bytes().to_vec());
                }
            }
        }
    }

    let Some(path) = path else {
        return err_resp(StatusCode::NOT_FOUND, "Artifact has nothing to save");
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (resolved, _) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    match std::fs::metadata(&resolved) {
        Ok(meta) if meta.len() > MAX_ARTIFACT_DOWNLOAD_BYTES => {
            return err_resp(StatusCode::PAYLOAD_TOO_LARGE, "File exceeds size limit");
        }
        Ok(_) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat file: {e}")),
    }
    match tokio::fs::read(&resolved).await {
        Ok(bytes) => bytes_response(bytes),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to read file: {e}")),
    }
}


pub(super) async fn api_artifact_run_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let req_body: RunArtifactTerminalBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            RunArtifactTerminalBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
            }
        };

    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);

    // Resolve disk path if the artifact references an existing safe file.
    let disk_resolved = artifact
        .path
        .as_deref()
        .map(|p| resolve_artifact_file(&state, &task, &artifact, p));

    let (script_content, disk_path): (String, Option<PathBuf>) =
        if let Some(Ok((canon, _))) = disk_resolved {
            let text = if let Some(ref c) = artifact.content {
                c.clone()
            } else {
                match std::fs::read(&canon) {
                    Ok(b) => String::from_utf8_lossy(&b[..b.len().min(MAX_FILE_READ_BYTES)]).to_string(),
                    Err(e) => {
                        return err_resp(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("Failed to read script file: {e}"),
                        );
                    }
                }
            };
            (text, Some(canon))
        } else if let Some(ref content) = artifact.content {
            (content.clone(), None)
        } else if let Some(Err(e)) = disk_resolved {
            return map_safe_file_err(e);
        } else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Artifact has no script content or file path to execute",
            );
        };

    if !is_shell_script_artifact(
        &artifact.kind,
        &artifact.title,
        artifact.path.as_deref(),
        Some(&script_content),
    ) {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only shell script artifacts (.sh / #!/...sh) can be executed in the embedded terminal",
        );
    }

    let interpreter = resolve_script_interpreter(artifact.path.as_deref(), Some(&script_content));

    // Resolve cwd: explicit override -> Helium inference (with fast timeout) -> task workspace / repo root -> home.
    let primary_repo = resolve_task_primary_repo_dir(&state, &task);
    let (resolved_cwd, cwd_source): (String, &'static str) = if let Some(explicit) = req_body
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && FsPath::new(s).is_dir())
    {
        (explicit.to_string(), "explicit")
    } else {
        let candidates =
            collect_script_cwd_candidates(&workspace, primary_repo.as_deref(), disk_path.as_deref());
        let helium_pick = if req_body.skip_helium.unwrap_or(false) {
            None
        } else {
            infer_script_cwd_with_helium(
                &workspace,
                &task,
                &artifact.title,
                &script_content,
                &candidates,
                &settings,
                state.orchestrator.uses_real_engines(),
            )
            .await
        };
        if let Some(picked) = helium_pick {
            (picked, "helium")
        } else if workspace.is_dir() {
            (workspace.to_string_lossy().to_string(), "workspace")
        } else if let Some(repo) = primary_repo.filter(|p| p.is_dir()) {
            (repo.to_string_lossy().to_string(), "workspace")
        } else {
            let home = dirs::home_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "/".to_string());
            (home, "home")
        }
    };

    let (exec_path, temp_path): (PathBuf, Option<PathBuf>) = if let Some(dp) = disk_path {
        (dp, None)
    } else {
        match write_temp_shell_script(&script_content) {
            Ok(tmp) => (tmp.clone(), Some(tmp)),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    };

    let script_name = FsPath::new(artifact.path.as_deref().unwrap_or(&artifact.title))
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&artifact.title)
        .to_string();
    let display_command = format!("{interpreter} {script_name}");

    match state
        .terminals
        .create_script_session(
            Some(task.id.clone()),
            Some(&resolved_cwd),
            &exec_path,
            &interpreter,
            display_command,
            req_body.cols,
            req_body.rows,
            temp_path,
        )
        .await
    {
        Ok(session) => (
            StatusCode::CREATED,
            Json(json!({
                "session": session,
                "cwd_source": cwd_source,
                "interpreter": interpreter,
                "script_name": script_name,
            })),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

