use super::{flag, json_body, with_query, Ack};
use crate::*;
use serde_json::{json, Value};

api_commands! { SettingsCommand, SettingsReply;
    read Get {} Get "/api/settings" => AppSettings, "load settings";
    write Patch { patch: Value } Patch "/api/settings", Some(patch.clone()) => AppSettings, "save settings";
    read ProviderLimits {} Get "/api/provider-limits" => ProviderLimitsStatus, "load provider limits";
    write CheckProviderLimits {} Post "/api/provider-limits/check" => ProviderLimitsStatus, "check provider limits";
    read IntegrationsStatus {} Get "/api/integrations/status" => IntegrationsStatusResponse, "load provider status";
    read Models { refresh: bool } Get format!("/api/integrations/models?refresh={refresh}") => IntegrationsModelsResponse, "load models";
    read TestIntegration { integration: String } Post "/api/integrations/test", json_body(&json!({ "integration": integration })) => IntegrationCheck, "test the provider";
    read AntigravityUsage { refresh: bool } Get format!("/api/integrations/antigravity/usage?refresh={refresh}") => AntigravityUsageResponse, "load Antigravity usage";
    read ClaudeUsage { refresh: bool } Get format!("/api/integrations/claude/usage?refresh={refresh}") => AntigravityUsageResponse, "load Claude usage";
    read ExternalStatus {} Get "/api/integrations/external/status" => ExternalIntegrationsStatus, "load integration status";
    write InstallBrowser {} Post "/api/integrations/browser/install" => ExternalIntegrationsStatus, "install the browser";
    read SetupStatus { refresh: bool } Get with_query("/api/setup/status", &[("refresh", flag(*refresh))]) => crate::SetupStatus, "check your tools";
    write InstallTool { id: String } Post route!("/api/setup/{}/install", id) => crate::SetupStatus, "install the tool";
    write SignInTool { id: String } Post route!("/api/setup/{}/sign-in", id) => Ack, "sign in";
    read ListAgents {} Get "/api/agents" => Vec<AgentStatusView>, "load agents";
    write CreateAgent { body: UpsertAgentReq } Post "/api/agents", json_body(body) => AgentStatusView, "add the agent";
    write UpdateAgent { id: String, body: UpsertAgentReq } Patch route!("/api/agents/{}", id), json_body(body) => AgentStatusView, "save the agent";
    write DeleteAgent { id: String } Delete route!("/api/agents/{}", id) => Ack, "remove the agent";
    read AgentUpdates { refresh: bool } Get format!("/api/agents/updates?refresh={refresh}") => AgentUpdatesStatusResponse, "check for agent updates";
    write UpdateAgents { agent_ids: Vec<String> } Post "/api/agents/updates", Some(if agent_ids.is_empty() { json!({}) } else { json!({ "agent_ids": agent_ids }) }) => UpdateAgentsResponse, "update the agents";
    write ReportError { report: ErrorReport } Post "/api/dev/error-reports", json_body(report) => ErrorReportResponse, "report the error";
}
