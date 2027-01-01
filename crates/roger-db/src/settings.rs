use super::Database;
use roger_backend_models::models::{
    normalize_acp_permission_mode, normalize_antigravity_permission_mode,
    normalize_claude_permission_mode, AntigravityUsageResponse, AppSettings, ModelPreset,
    PatchSettingsReq,
};
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL
        );
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
    pub fn setting_value(conn: &Connection, key: &str) -> Result<Option<String>, String> {
        conn.query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn save_setting_value(
        conn: &Connection,
        key: &str,
        value_json: &str,
    ) -> Result<(), String> {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, ?2)",
            params![key, value_json],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut settings: AppSettings = match val {
            Some(s) => match serde_json::from_str(&s) {
                Ok(parsed) => parsed,
                Err(e) => {
                    eprintln!("Warning: corrupt settings JSON in database, using defaults: {e}");
                    AppSettings::default()
                }
            },
            None => AppSettings::default(),
        };
        settings.antigravity_permission_mode =
            normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
        settings.claude_permission_mode =
            normalize_claude_permission_mode(&settings.claude_permission_mode);
        settings.acp_permission_mode =
            normalize_acp_permission_mode(&settings.acp_permission_mode);
        settings.orchestrator_canvas_mode =
            roger_backend_models::models::normalize_orchestrator_canvas_mode(&settings.orchestrator_canvas_mode);
        settings.node_routing_excluded_nodes =
            roger_backend_models::models::normalize_node_routing_excluded_nodes(
                &settings.node_routing_excluded_nodes,
            );
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_cached_claude_usage(
        &self,
    ) -> Result<Option<AntigravityUsageResponse>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'claude_acp_usage'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match val {
            Some(s) => Ok(serde_json::from_str(&s).ok()),
            None => Ok(None),
        }
    }

    pub fn save_cached_claude_usage(
        &self,
        usage: &AntigravityUsageResponse,
    ) -> Result<(), String> {
        let json = serde_json::to_string(usage).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('claude_acp_usage', ?1)",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_hub_setup(
        &self,
    ) -> Result<Option<roger_backend_models::worker_types::HubSetupRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let Some(raw) = Self::setting_value(&conn, "hub_setup")? else {
            return Ok(None);
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|e| format!("parse hub_setup: {e}"))
    }

    pub fn save_hub_setup(
        &self,
        setup: Option<&roger_backend_models::worker_types::HubSetupRecord>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        match setup {
            Some(record) => {
                let json = serde_json::to_string(record).map_err(|e| e.to_string())?;
                Self::save_setting_value(&conn, "hub_setup", &json)
            }
            None => conn
                .execute("DELETE FROM settings WHERE key = 'hub_setup'", [])
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    }

    pub fn patch_settings(&self, req: PatchSettingsReq) -> Result<AppSettings, String> {
        let mut s = self.get_settings()?;
        if let Some(v) = req.user_name {
            s.user_name = v.trim().to_string();
        }
        if let Some(v) = req.theme {
            s.theme = v;
        }
        if let Some(v) = req.accent {
            s.accent = v;
        }
        if let Some(v) = req.send_with_cmd_enter {
            s.send_with_cmd_enter = v;
        }
        if let Some(v) = req.execution_mode {
            s.execution_mode = v;
        }
        if let Some(v) = req.antigravity_cli_path {
            s.antigravity_cli_path = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_model {
            s.antigravity_model = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_agent {
            s.antigravity_agent = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_minimal_customizations {
            s.antigravity_minimal_customizations = v;
        }
        if let Some(v) = req.antigravity_working_dir {
            s.antigravity_working_dir = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_permission_mode {
            s.antigravity_permission_mode = normalize_antigravity_permission_mode(&v);
        }
        if let Some(v) = req.claude_cli_path {
            s.claude_cli_path = v.trim().to_string();
        }
        if let Some(v) = req.claude_model {
            s.claude_model = v.trim().to_string();
        }
        if let Some(v) = req.claude_permission_mode {
            s.claude_permission_mode = normalize_claude_permission_mode(&v);
        }
        if let Some(v) = req.acp_permission_mode {
            s.acp_permission_mode = normalize_acp_permission_mode(&v);
        }
        if let Some(v) = req.claude_minimal_mode {
            s.claude_minimal_mode = v;
        }
        if let Some(v) = req.linear_api_key {
            s.linear_api_key = v.trim().to_string();
        }
        if let Some(v) = req.slack_bot_token {
            s.slack_bot_token = v.trim().to_string();
        }
        if let Some(v) = req.slack_user_token {
            s.slack_user_token = v.trim().to_string();
        }
        if let Some(v) = req.orchestration_dispatch_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_dispatch_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_dispatch_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_dispatch_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_easy_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_easy_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_easy_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_easy_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_medium_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_medium_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_medium_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_medium_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_hard_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_hard_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_hard_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_hard_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_hardest_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_hardest_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_hardest_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_hardest_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_3d_build_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_3d_build_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_3d_build_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_3d_build_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_3d_design_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_3d_design_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_3d_design_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_3d_design_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_fast_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_fast_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_fast_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_fast_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_define_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_define_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_define_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_define_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.work_type_index_overrides {
            s.work_type_index_overrides = v.normalized();
        }
        if let Some(v) = req.orchestrator_canvas_mode {
            s.orchestrator_canvas_mode = roger_backend_models::models::normalize_orchestrator_canvas_mode(&v);
        }
        if let Some(v) = req.auto_resume_threads {
            s.auto_resume_threads = v;
        }
        if let Some(v) = req.auto_generate_plan_explainer_video {
            s.auto_generate_plan_explainer_video = v;
        }
        if let Some(v) = req.onboarding_completed_at {
            s.onboarding_completed_at = v.trim().to_string();
        }
        if let Some(v) = req.dev_auto_fix_errors {
            s.dev_auto_fix_errors = v;
        }
        if let Some(v) = req.auto_switch_on_provider_limit {
            s.auto_switch_on_provider_limit = v;
        }
        if let Some(v) = req.fallback_on_claude_limit {
            s.fallback_on_claude_limit = v.normalized();
        }
        if let Some(v) = req.fallback_on_antigravity_limit {
            s.fallback_on_antigravity_limit = v.normalized();
        }
        if let Some(v) = req.model_presets {
            let mut seen = std::collections::HashSet::new();
            s.model_presets = v
                .into_iter()
                .filter_map(ModelPreset::normalized)
                .filter(|preset| seen.insert(preset.id.clone()))
                .collect();
        }
        if let Some(v) = req.compute_caps_enabled {
            s.compute_caps_enabled = v;
        }
        if let Some(v) = req.compute_auto_pause_enabled {
            s.compute_auto_pause_enabled = v;
        }
        if let Some(v) = req.compute_max_cpu_pct {
            s.compute_max_cpu_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_gpu_pct {
            s.compute_max_gpu_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_ram_pct {
            s.compute_max_ram_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_concurrent_tasks {
            s.compute_max_concurrent_tasks = v.clamp(1, 16);
        }
        if let Some(v) = req.compute_max_heavy_commands {
            s.compute_max_heavy_commands = v.clamp(1, 8);
        }
        if let Some(v) = req.compute_sleep_idle_minutes {
            s.compute_sleep_idle_minutes = v.min(120);
        }
        if let Some(v) = req.compute_queue_paused {
            s.compute_queue_paused = v;
        }
        if let Some(v) = req.performance_strip_style {
            s.performance_strip_style = roger_backend_models::models::normalize_performance_strip_style(&v);
        }
        if let Some(v) = req.ticket_manager_autopilot {
            s.ticket_manager_autopilot = v;
        }
        if let Some(v) = req.ticket_manager_move_to_started {
            s.ticket_manager_move_to_started = v;
        }
        if let Some(v) = req.node_routing_mode {
            s.node_routing_mode = v;
        }
        if let Some(v) = req.node_routing_instructions {
            s.node_routing_instructions =
                roger_backend_models::models::normalize_node_routing_instructions(&v);
        }
        if let Some(v) = req.node_routing_excluded_nodes {
            s.node_routing_excluded_nodes =
                roger_backend_models::models::normalize_node_routing_excluded_nodes(&v);
        }
        if let Some(v) = req.local_no_project_work {
            s.local_no_project_work = v;
        }
        if let Some(v) = req.projects_root {
            s.projects_root = v.trim().to_string();
        }
        self.save_settings(&s)?;
        Ok(s)
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
