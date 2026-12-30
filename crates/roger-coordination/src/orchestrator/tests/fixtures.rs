use roger_coordination::state::AppState;
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::StatusCode;
use serde_json::Value;
use tokio::net::TcpListener;
use uuid::Uuid;

pub(super) async fn spawn_test_server() -> (String, AppState, std::path::PathBuf) {
    let tmp = std::env::temp_dir().join(format!("roger-orch-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let agents = AgentRegistry::open(&tmp).unwrap();
    let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
    let app = crate::test_app::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), state, tmp)
}

pub(super) fn git_sync(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(super) fn init_temp_git_repo(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).unwrap();
    git_sync(dir, &["init", "-b", "main"]);
    git_sync(dir, &["config", "user.name", "Test User"]);
    git_sync(dir, &["config", "user.email", "test@example.com"]);
    std::fs::write(dir.join("shared.txt"), "base line\n").unwrap();
    git_sync(dir, &["add", "-A"]);
    git_sync(dir, &["commit", "-m", "initial commit"]);
}

pub(super) async fn post_json(url: String, body: Value) -> (StatusCode, Value) {
    let resp = reqwest::Client::new().post(url).json(&body).send().await.unwrap();
    let status = resp.status();
    (status, resp.json().await.unwrap())
}

