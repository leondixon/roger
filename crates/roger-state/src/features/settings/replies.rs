use super::{effective_worker_max_slots, field, FormError, CREDENTIALS};
use crate::logic::integrations::dates::parse_iso_ms;
use crate::{AppState, BackendEffect};
use roger_core::NativeAction;
use roger_protocol::{
    ApiCommand, ApiResponse, IntegrationCheck, McpCommand, McpReply, SettingsCommand,
    SettingsReply, WorkerCatchUp, WorkerCommand, WorkerNodeStatus, WorkerNodeView, WorkerReply,
};

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

pub fn status_label(status: WorkerNodeStatus) -> &'static str {
    match status {
        WorkerNodeStatus::Online => "Online",
        WorkerNodeStatus::Degraded => "Degraded",
        WorkerNodeStatus::Draining => "Draining",
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => "Offline",
    }
}

fn span(secs: u64) -> String {
    match secs {
        0..60 => "under 1 min".to_string(),
        60..3_600 => format!("{} min", secs / 60),
        3_600..86_400 => format!("{} h", secs / 3_600),
        _ => format!("{} d", secs / 86_400),
    }
}

pub fn worker_status_line(worker: &WorkerNodeView, now_ms: i64) -> String {
    let status = status_label(worker.status);
    let offline = matches!(
        worker.status,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
    );
    let seen = worker.last_seen_at.as_deref().and_then(parse_iso_ms);
    match seen.filter(|_| offline) {
        Some(seen) => match u64::try_from((now_ms - seen) / 1_000).unwrap_or(0) {
            0..60 => format!("{status} · last seen just now"),
            secs => format!("{status} · last seen {} ago", span(secs)),
        },
        None => status.to_string(),
    }
}

pub fn catch_up_summary(catch_up: &WorkerCatchUp) -> Option<String> {
    let mut parts = Vec::new();
    if catch_up.away_secs > 0 {
        parts.push(format!("Back after {}", span(catch_up.away_secs)));
    }
    if catch_up.turns_received > 0 {
        parts.push(format!(
            "{} received",
            counted(catch_up.turns_received as usize, "turn")
        ));
    }
    if catch_up.config_updated {
        parts.push("config updated".to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

impl AppState {
    fn drop_fields(&mut self, ids: &[&str]) {
        let fields = &mut self.features.shell.fields;
        fields.retain(|id, _| !ids.contains(&id.as_str()));
    }

    fn worker_name(&self, id: &str) -> String {
        let worker = self.workers.iter().find(|w| w.id == id);
        worker.map_or_else(|| id.to_string(), |w| w.name.clone())
    }

    // why: runs before the answer is applied, so what it removes can still be named.
    pub(crate) fn settle_settings(&mut self, command: &ApiCommand, response: &ApiResponse) {
        match (command, response) {
            (ApiCommand::Settings(command), ApiResponse::Settings(reply)) => {
                self.settle_app_settings(command, reply);
            }
            (ApiCommand::Mcp(command), ApiResponse::Mcp(reply)) => self.settle_mcp(command, reply),
            (ApiCommand::Worker(command), ApiResponse::Worker(reply)) => {
                self.settle_worker(command, reply);
            }
            _ => {}
        }
    }

    fn settle_app_settings(&mut self, command: &SettingsCommand, reply: &SettingsReply) {
        match (command, reply) {
            (
                SettingsCommand::TestIntegration { integration },
                SettingsReply::TestIntegration(check),
            ) => self.announce_check(integration, check),
            (SettingsCommand::Models { refresh: true }, _) => {
                if std::mem::take(&mut self.features.settings.refreshing_models) {
                    self.set_success_toast("Models refreshed");
                }
            }
            (SettingsCommand::ExternalStatus {}, _) => {
                if std::mem::take(&mut self.features.settings.refreshing_external) {
                    self.set_success_toast("Integration status refreshed");
                }
            }
            (SettingsCommand::InstallBrowser {}, SettingsReply::InstallBrowser(status)) => {
                if status.browser.playwright_available {
                    self.set_success_toast("Playwright installed and ready");
                }
            }
            (SettingsCommand::CreateAgent { body }, _) => {
                self.drop_fields(&field::AGENT);
                self.set_success_toast(format!("Added agent {}", body.name));
                self.enqueue(SettingsCommand::AgentUpdates { refresh: true });
            }
            (SettingsCommand::UpdateAgent { body, .. }, _) => {
                self.drop_fields(&field::AGENT);
                self.set_success_toast(format!("Updated agent {}", body.name));
                self.enqueue(SettingsCommand::AgentUpdates { refresh: true });
            }
            (SettingsCommand::DeleteAgent { id }, _) => {
                let agent = self.agents.iter().find(|a| a.id == *id);
                let name = agent.map_or_else(|| id.clone(), |a| a.name.clone());
                self.set_success_toast(format!("Deleted agent {name}"));
            }
            (SettingsCommand::Patch { patch }, SettingsReply::Patch(settings)) => {
                if patch.get("projects_root").is_some() {
                    self.drop_fields(&[field::PROJECTS_ROOT]);
                    self.set_success_toast("Saved projects folder");
                }
                if patch.get("linear_api_key").is_some() {
                    self.features.linear.workspace = None;
                }
                if !self.features.settings.draft.saving_credentials {
                    return;
                }
                let saved = CREDENTIALS.map(|(id, key)| {
                    let stored = match key {
                        "linear_api_key" => &settings.linear_api_key,
                        _ => &settings.slack_user_token,
                    };
                    let typed = self.features.shell.fields.get(id);
                    typed.is_none_or(|text| text.trim() == stored)
                });
                if saved.iter().all(|saved| *saved) {
                    self.features.settings.draft.saving_credentials = false;
                    self.drop_fields(&CREDENTIALS.map(|(id, _)| id));
                    self.set_success_toast("API credentials saved");
                    self.enqueue(SettingsCommand::ExternalStatus {});
                }
            }
            _ => {}
        }
    }

    fn announce_check(&mut self, integration: &str, check: &IntegrationCheck) {
        if let Some(integrations) = &mut self.features.settings.integrations {
            match integration {
                "antigravity" => integrations.antigravity = check.clone(),
                "claude_code" => integrations.claude_code = check.clone(),
                _ => {}
            }
        }
        if check.available {
            self.set_success_toast(format!("{}: Connected", check.name));
        } else {
            self.set_info_toast(format!("{}: Not ready — see details", check.name));
        }
    }

    fn settle_mcp(&mut self, command: &McpCommand, reply: &McpReply) {
        match (command, reply) {
            (McpCommand::CreateServer { body }, _) => {
                let editing = self.features.settings.draft.mcp.editing.as_deref();
                let verb = if editing == Some(&body.id) {
                    "Updated"
                } else if self.field_text(field::MCP_ID).trim() == body.id {
                    "Added"
                } else {
                    "Imported"
                };
                if verb != "Imported" {
                    self.reset_mcp_form();
                }
                self.set_success_toast(format!("{verb} MCP server {}", body.name));
                if !self.features.settings.discovered_mcp_servers.is_empty() {
                    self.enqueue(McpCommand::Discover {});
                }
            }
            (McpCommand::DeleteServer { id }, _) => {
                let server = self.mcp_servers.iter().find(|s| s.id == *id);
                let name = server.map_or_else(|| id.clone(), |s| s.name.clone());
                if self.features.settings.draft.mcp.editing.as_ref() == Some(id) {
                    self.reset_mcp_form();
                }
                self.set_success_toast(format!("Removed MCP server {name}"));
                if !self.features.settings.discovered_mcp_servers.is_empty() {
                    self.enqueue(McpCommand::Discover {});
                }
            }
            (McpCommand::Import { .. }, _) => {
                self.drop_fields(&[field::MCP_JSON]);
                if !self.features.settings.discovered_mcp_servers.is_empty() {
                    self.enqueue(McpCommand::Discover {});
                }
            }
            (McpCommand::CreateSetup { .. }, _) => {
                if std::mem::take(&mut self.features.settings.draft.card_pending) {
                    self.drop_fields(&[field::MCP_CARD]);
                    self.settings_open = false;
                }
            }
            (McpCommand::StartSignIn { .. }, McpReply::StartSignIn(reply)) => {
                let open = NativeAction::OpenExternal(reply.url.clone());
                self.pending_effects.push(BackendEffect::Native(open));
            }
            _ => {}
        }
    }

    fn settle_worker(&mut self, command: &WorkerCommand, reply: &WorkerReply) {
        match (command, reply) {
            (WorkerCommand::Pair { .. }, reply) => {
                self.drop_fields(&field::WORKER);
                self.features.settings.draft.pair_without_sync = false;
                if let WorkerReply::Pair(worker) = reply {
                    self.set_success_toast(format!("Paired worker \"{}\"", worker.name));
                }
            }
            (WorkerCommand::Delete { id }, _) => {
                let name = self.worker_name(id);
                self.set_success_toast(format!("Removed worker \"{name}\""));
            }
            (WorkerCommand::Test { .. }, WorkerReply::Test(worker)) => self.announce_test(worker),
            (WorkerCommand::Drain { .. }, WorkerReply::Drain(worker)) => {
                self.set_info_toast(format!("Draining {}", worker.name));
            }
            (WorkerCommand::Update { body, .. }, WorkerReply::Update(worker))
                if body.enabled == Some(true) =>
            {
                self.set_success_toast(format!("Resumed {}", worker.name));
            }
            (WorkerCommand::Update { body, .. }, WorkerReply::Update(worker))
                if body.max_slots_override.is_some() =>
            {
                let max = effective_worker_max_slots(worker);
                self.features
                    .shell
                    .fields
                    .insert(field::worker_max_slots(&worker.id), max.to_string());
                self.set_success_toast(format!("{} max threads set to {max}", worker.name));
            }
            (WorkerCommand::Upgrade { .. }, WorkerReply::Upgrade(worker))
            | (WorkerCommand::ForceUpgrade { .. }, WorkerReply::ForceUpgrade(worker)) => {
                self.announce_worker_upgrade(worker);
            }
            (WorkerCommand::UpgradeWhenIdle { .. }, WorkerReply::UpgradeWhenIdle(worker)) => {
                if worker.update_status.state == roger_protocol::WorkerUpdateState::WaitingForIdle {
                    self.set_info_toast(format!("{} will update when it is idle", worker.name));
                } else {
                    self.announce_worker_upgrade(worker);
                }
            }
            (WorkerCommand::SyncConfig { id, .. }, WorkerReply::SyncConfig(reply)) => {
                let name = self.worker_name(id);
                self.set_success_toast(format!(
                    "Synced {name} ({} MCP, {} agents)",
                    reply.result.mcp_server_count, reply.result.agent_count
                ));
            }
            (WorkerCommand::SyncAll { .. }, WorkerReply::SyncAll(reply)) => {
                let total = reply.results.len();
                let done = reply.results.iter().filter(|r| r.ok).count();
                if done == total {
                    self.set_success_toast(format!("Synced {}", counted(done, "worker")));
                } else {
                    self.set_warning_toast(format!(
                        "Synced {done} of {total} workers ({} failed)",
                        total - done
                    ));
                }
            }
            (WorkerCommand::EvaluateRouting {}, _) => {
                self.drop_fields(&[field::NODE_ROUTING_INSTRUCTIONS]);
            }
            (WorkerCommand::ListGithubTokens {}, WorkerReply::ListGithubTokens(reply)) => {
                self.features.settings.worker_github_tokens = reply.tokens.clone();
            }
            (WorkerCommand::UpsertGithubToken { .. }, WorkerReply::UpsertGithubToken(reply)) => {
                self.features.settings.worker_github_tokens = reply.tokens.clone();
                self.features.settings.draft.github_token_error = None;
                self.drop_fields(&[field::GITHUB_TOKEN_OWNER, field::GITHUB_TOKEN_VALUE]);
                self.set_success_toast("Saved GitHub token");
            }
            (WorkerCommand::DeleteGithubToken { owner }, WorkerReply::DeleteGithubToken(reply)) => {
                self.features.settings.worker_github_tokens = reply.tokens.clone();
                self.features.settings.draft.github_token_error = None;
                self.set_success_toast(format!("Removed GitHub token for {owner}"));
            }
            (WorkerCommand::SetProjectsRoot { .. }, WorkerReply::SetProjectsRoot(worker)) => {
                self.features
                    .shell
                    .fields
                    .remove(&field::worker_projects_root(&worker.id));
                self.set_success_toast(format!("Saved projects folder for {}", worker.name));
            }
            _ => {}
        }
    }

    fn announce_worker_upgrade(&mut self, worker: &WorkerNodeView) {
        if worker.update_status.state == roger_protocol::WorkerUpdateState::Restarting {
            self.set_info_toast(format!("{} is restarting with the new build", worker.name));
        } else if let Some(note) = worker
            .update_status
            .error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.set_info_toast(note.to_string());
        } else {
            self.set_info_toast(format!("{} is already up to date", worker.name));
        }
    }

    fn announce_test(&mut self, worker: &WorkerNodeView) {
        let message = format!("{}: {}", worker.name, status_label(worker.status));
        match worker.status {
            WorkerNodeStatus::Online | WorkerNodeStatus::Degraded => {
                self.set_success_toast(message);
            }
            _ => self.set_warning_toast(message),
        }
    }

    pub(crate) fn settings_failure(&mut self, command: &ApiCommand, message: &str) -> bool {
        let message = message.to_string();
        let draft = &mut self.features.settings.draft;
        match command {
            ApiCommand::Settings(SettingsCommand::CreateAgent { .. }) => {
                draft.agent_error = Some(FormError::Failed(message));
            }
            ApiCommand::Settings(SettingsCommand::Patch { .. }) => {
                draft.saving_credentials = false;
                return false;
            }
            ApiCommand::Mcp(McpCommand::Import { .. }) => draft.mcp.error = Some(FormError::Failed(message)),
            ApiCommand::Mcp(McpCommand::CreateServer { body }) => {
                let typed = self.features.shell.fields.get(field::MCP_ID);
                if typed.is_none_or(|id| id.trim() != body.id) {
                    return false;
                }
                draft.mcp.error = Some(FormError::Failed(message));
            }
            ApiCommand::Mcp(McpCommand::CreateSetup { .. }) if draft.card_pending => {
                draft.card_pending = false;
                draft.card_error = Some(FormError::Failed(message));
            }
            ApiCommand::Worker(WorkerCommand::Pair { .. }) => draft.pair_error = Some(FormError::Failed(message)),
            ApiCommand::Worker(
                WorkerCommand::UpsertGithubToken { .. } | WorkerCommand::DeleteGithubToken { .. },
            ) => draft.github_token_error = Some(message),
            ApiCommand::Hub(roger_protocol::HubCommand::Setup { .. }) => {
                self.features.settings.hub.setup_error = Some(message);
            }
            ApiCommand::Hub(roger_protocol::HubCommand::StopSetup {}) => {
                self.features.settings.hub.stop_error = Some(message);
            }
            _ => return false,
        }
        self.settings_open
    }
}
