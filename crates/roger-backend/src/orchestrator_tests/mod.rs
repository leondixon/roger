use crate::coordination::orchestrator::*;
use serde_json::{json, Value};

#[path = "../../../roger-coordination/src/orchestrator/lifecycle_fixture.rs"]
mod lifecycle_fixture;
#[path = "../../../roger-coordination/src/orchestrator/fallback_fixture.rs"]
mod fallback_fixture;

mod autonomy_tests;
mod base_sync_tests;
mod blocker_tests;
mod card_routing_tests;
mod clank_tests;
mod fallback_tests;
mod handoff_tests;
mod hub_placement_tests;
mod lifecycle_tests;
mod machine_runs_tests;
mod model_switch_tests;
mod queued_messages_tests;
#[cfg(feature = "desktop")]
mod repo_card_tests;
mod safeguard_tests;
mod status_refs_tests;
mod subthreads_tests;
mod threads;
mod turbo_tests;
mod wakeups_tests;
mod worker_link_tests;

impl lifecycle_fixture::Fixture {
    pub(super) async fn task_complete(&self, id: &str) -> Value {
        let resp: Value = self
            .client
            .post(format!("{}/mcp/orchestrator?role=task-worker", self.base))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "task_complete", "arguments": { "task_id": id, "summary": "Done" } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str::<Value>(text).unwrap()["task"].clone()
    }

    pub(super) fn on_main(&self, name: &str) -> bool {
        self.repo.join(name).exists()
    }

    pub(super) async fn enable_hub(&self) {
        if self.state.server.is_hub() {
            return;
        }
        let resp = self
            .client
            .post(format!("{}/api/hub/setup", self.base))
            .json(&json!({ "name": "Test Hub", "project_work": true }))
            .send()
            .await
            .unwrap();
        assert!(
            resp.status().is_success(),
            "enable_hub failed: {}",
            resp.status()
        );
    }
}
