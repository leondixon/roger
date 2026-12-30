use super::fallback::{save_ready_engines, FallbackEngine};
use crate::db::Database;
use crate::models::{AppSettings, UpsertAgentReq};
use crate::runtime::agent_registry::{resolve_mock_acp_binary, AgentRegistry};
use crate::runtime::provider_limits::{self, ExceededWindow, LimitObservation, LimitProvider};
use chrono::Utc;
use roger_coordination::state::AppState;
use std::path::PathBuf;

pub(super) const LIMIT_TEXT: &str = "You've hit your limit";

pub(super) fn engine(id: &str, models: &[&str], orchestrator: Option<&str>) -> FallbackEngine {
    FallbackEngine {
        id: id.into(),
        builtin: true,
        default_model: models.first().copied().unwrap_or_default().into(),
        models: models.iter().map(|m| m.to_string()).collect(),
        orchestrator_model: orchestrator.map(str::to_string),
    }
}

pub(super) fn exhaust(db: &Database, provider: LimitProvider) {
    let obs = LimitObservation {
        exceeded: vec![ExceededWindow {
            id: "five_hour".into(),
            resets_at: Some((Utc::now() + chrono::Duration::hours(1)).to_rfc3339()),
            in_credit_usage: false,
        }],
        ..Default::default()
    };
    provider_limits::apply(db, provider, &obs).unwrap();
}

pub(super) fn save_with(db: &Database, change: impl FnOnce(&mut AppSettings)) {
    let mut settings = db.get_settings().unwrap();
    change(&mut settings);
    db.save_settings(&settings).unwrap();
}

pub(super) struct Harness {
    pub(super) state: AppState,
    pub(super) dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    pub(super) fn new(claude_refuses: bool, agy_refuses: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("clankers-limit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.join("data"), 0);
        save_with(&state.db, |s| {
            s.execution_mode = "Off".into();
            s.antigravity_working_dir = dir.to_string_lossy().to_string();
        });
        let harness = Self { state, dir };
        harness.register("claude", claude_refuses);
        harness.register("agy", agy_refuses);
        save_ready_engines(
            &harness.state.db,
            vec![
                engine("claude", &["mock-default"], None),
                engine("agy", &["mock-default"], None),
            ],
        )
        .unwrap();
        harness
    }

    pub(super) fn register(&self, id: &str, refuses: bool) {
        let mock = resolve_mock_acp_binary().expect("run `cargo build --bin clankers-mock-acp`");
        self.state
            .agents
            .upsert(UpsertAgentReq {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                transport: "acp".into(),
                command: mock.to_string_lossy().to_string(),
                args: refuses
                    .then(|| "--quota-exceeded".to_string())
                    .into_iter()
                    .collect(),
                env: [("MOCK_ACP_FAST".to_string(), "1".to_string())].into(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
    }
}
