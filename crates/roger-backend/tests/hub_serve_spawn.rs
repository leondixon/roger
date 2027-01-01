#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use serde_json::{json, Value};
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// why: the app kills its backend this long after asking it to stop.
const APP_QUIT_GRACE: Duration = Duration::from_secs(2);
const TOKEN: &str = "hub-serve-spawn-test";

struct Hub {
    process: Child,
    root: PathBuf,
    url: String,
    client: reqwest::Client,
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Hub {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("roger-hub-spawn-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("home")).unwrap();
        Self::start_in(root).await
    }

    async fn start_in(root: PathBuf) -> Self {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
            .to_string();
        let log = File::create(root.join("hub.log")).unwrap();
        // why: Cargo sets RUST_MIN_STACK for tests, and a hub that inherits it hides a stack overflow.
        let process = Command::new(env!("CARGO_BIN_EXE_roger-backend"))
            .args(["hub", "serve", "--allow-non-tailscale"])
            .args(["--name", "scratch", "--bind", "127.0.0.1", "--port", &port])
            .arg("--data-dir")
            .arg(root.join("data"))
            .env_clear()
            .env("HOME", root.join("home"))
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .env("ROGER_HUB_TOKEN", TOKEN)
            .env("ROGER_DISABLE_PREWARM", "1")
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut hub = Self {
            process,
            root,
            url: format!("http://127.0.0.1:{port}"),
            client: reqwest::Client::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while !hub.answers().await {
            assert!(hub.is_running() && Instant::now() < deadline, "{}", hub.log());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        hub
    }

    async fn quit_and_start_again(mut self) -> Self {
        let pid = self.process.id().to_string();
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
        let deadline = Instant::now() + APP_QUIT_GRACE;
        while self.is_running() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let root = self.root.with_extension("restarted");
        let _ = self.process.kill();
        self.process.wait().unwrap();
        fs::rename(&self.root, &root).unwrap();
        Self::start_in(root).await
    }

    async fn add_mock_agent(&self) {
        self.post(
            "/api/agents",
            json!({
                "id": "mock",
                "name": "Mock",
                "command": env!("CARGO_BIN_EXE_roger-mock-acp"),
                "env": { "MOCK_ACP_FAST": "1" },
                "default_model": "mock-default"
            }),
        )
        .await;
    }

    async fn get(&self, path: &str) -> Value {
        let request = self.client.get(format!("{}{path}", self.url));
        let response = request.bearer_auth(TOKEN).send().await.unwrap();
        response.json().await.unwrap()
    }

    async fn start_reply(&self, prompt: &str) -> String {
        let orchestrator = self.get("/api/orchestrator").await;
        let id = orchestrator["chat"]["id"].as_str().unwrap().to_string();
        self.post(
            &format!("/api/chats/{id}/messages"),
            json!({ "content": prompt, "agent_id": "mock", "model": "mock-default" }),
        )
        .await;
        id
    }

    async fn replies(&self, chat_id: &str) -> Vec<String> {
        let messages = self.get(&format!("/api/chats/{chat_id}/messages")).await;
        let messages = messages.as_array().unwrap().iter();
        messages
            .filter(|message| message["role"] == "assistant")
            .map(|message| message["content"].as_str().unwrap().to_string())
            .collect()
    }

    fn is_running(&mut self) -> bool {
        self.process.try_wait().unwrap().is_none()
    }

    fn log(&self) -> String {
        fs::read_to_string(self.root.join("hub.log")).unwrap()
    }

    async fn answers(&self) -> bool {
        self.client
            .get(format!("{}/api/projects", self.url))
            .bearer_auth(TOKEN)
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let response = self
            .client
            .post(format!("{}{path}", self.url))
            .bearer_auth(TOKEN)
            .json(&body)
            .send()
            .await
            .unwrap_or_else(|error| panic!("{path}: {error}\n{}", self.log()));
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap()
    }
}

#[tokio::test]
async fn hub_serve_survives_starting_a_thread_on_itself() {
    let mut hub = Hub::start().await;
    hub.add_mock_agent().await;

    let answer = hub
        .post(
            "/mcp/orchestrator?role=orchestrator",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Greet the hub operator",
                        "goal": "Say hello",
                        "agent_id": "mock",
                        "model": "mock-default",
                        "requested_node_id": "hub"
                    }
                }
            }),
        )
        .await;

    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    let spawned: Value = serde_json::from_str(text).unwrap_or_else(|_| panic!("{text}"));
    assert_eq!(spawned["started"], true, "{spawned}");
    assert!(hub.answers().await && hub.is_running(), "{}", hub.log());
}

#[tokio::test]
async fn quitting_keeps_the_part_of_a_reply_already_written() {
    let hub = Hub::start().await;
    hub.add_mock_agent().await;
    let chat = hub.start_reply("waitcancel").await;
    let deadline = Instant::now() + Duration::from_secs(30);
    while hub.get("/api/streams").await[0]["content"] != "Partial output before cancel" {
        assert!(Instant::now() < deadline, "{}", hub.log());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let hub = hub.quit_and_start_again().await;
    assert_eq!(
        hub.replies(&chat).await,
        ["_This reply was interrupted before it finished._\n\nPartial output before cancel"]
    );
    assert_eq!(hub.get("/api/streams").await, json!([]));
}

#[tokio::test]
async fn a_reply_the_agent_did_not_finish_says_so() {
    let hub = Hub::start().await;
    hub.add_mock_agent().await;
    let chat = hub.start_reply("trigger_partial_failure").await;
    let deadline = Instant::now() + Duration::from_secs(30);
    while hub.replies(&chat).await.is_empty() {
        assert!(Instant::now() < deadline, "{}", hub.log());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        hub.replies(&chat).await,
        ["_This reply was interrupted before it finished._\n\nPartial output before the failure"]
    );
}
