#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use serde_json::{json, Value};
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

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
    hub.post(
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
