use roger_protocol::{AgentStatusView, IntegrationsModelsResponse, ProviderPermissionModeOption};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionMode {
    pub id: String,
    pub name: String,
    pub short_label: Option<String>,
    pub description: String,
    pub is_bypass: bool,
}

struct DefaultMode {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    bypass_label: Option<&'static str>,
}

const fn mode(id: &'static str, name: &'static str, description: &'static str) -> DefaultMode {
    DefaultMode {
        id,
        name,
        description,
        bypass_label: None,
    }
}

const fn bypass(
    id: &'static str,
    name: &'static str,
    label: &'static str,
    description: &'static str,
) -> DefaultMode {
    DefaultMode {
        id,
        name,
        description,
        bypass_label: Some(label),
    }
}

const ANTIGRAVITY_TURBO: DefaultMode = bypass(
    "bypass",
    "Turbo",
    "Turbo",
    "Auto-approve all edits and commands without asking.",
);

const ANTIGRAVITY_MODES: [DefaultMode; 5] = [
    mode(
        "default",
        "Default",
        "Ask before edits and commands, per your permission settings.",
    ),
    mode(
        "accept-edits",
        "Accept edits",
        "Approve file edits in the workspace without asking.",
    ),
    mode(
        "auto",
        "Auto",
        "Approve edits and safe commands; ask before irreversible actions.",
    ),
    mode("plan", "Plan", "Plan carefully before executing a task."),
    ANTIGRAVITY_TURBO,
];

const CLAUDE_MODES: [DefaultMode; 6] = [
    mode("default", "Default", "Ask before edits and commands."),
    mode(
        "acceptEdits",
        "Accept edits",
        "Auto-approve file edits in the workspace.",
    ),
    mode(
        "auto",
        "Auto",
        "Auto-approve safe actions; ask before risky ones.",
    ),
    mode("plan", "Plan", "Plan carefully without making edits."),
    mode(
        "dontAsk",
        "Don't ask",
        "Deny tools that would prompt instead of asking.",
    ),
    bypass(
        "bypassPermissions",
        "Bypass permissions",
        "Bypass",
        "Skip all permission prompts.",
    ),
];

const GENERIC_ACP_MODES: [DefaultMode; 2] = [
    mode("default", "Default", "Ask before running tool actions."),
    bypass(
        "bypass",
        "Turbo",
        "Turbo",
        "Auto-approve all tool permission requests without asking.",
    ),
];

impl DefaultMode {
    fn resolve(&self) -> PermissionMode {
        PermissionMode {
            id: self.id.to_string(),
            name: self.name.to_string(),
            short_label: self.bypass_label.map(str::to_string),
            description: self.description.to_string(),
            is_bypass: self.bypass_label.is_some(),
        }
    }
}

fn first_filled(options: [&str; 3]) -> String {
    options
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn live_mode(
    live: &ProviderPermissionModeOption,
    defaults: &[DefaultMode],
    bypass_label: Option<&str>,
) -> PermissionMode {
    let id = live.id.trim();
    let known = defaults.iter().find(|m| m.id.eq_ignore_ascii_case(id));
    PermissionMode {
        id: id.to_string(),
        name: first_filled([live.name.trim(), known.map_or("", |m| m.name), id]),
        short_label: bypass_label.map(str::to_string),
        description: first_filled([
            live.description.trim(),
            known.map_or("", |m| m.description),
            "",
        ]),
        is_bypass: bypass_label.is_some(),
    }
}

fn unique_live(live: &[ProviderPermissionModeOption]) -> Vec<&ProviderPermissionModeOption> {
    let mut seen = HashSet::new();
    live.iter()
        .filter(|item| {
            let key = item.id.trim().to_lowercase();
            !key.is_empty() && seen.insert(key)
        })
        .collect()
}

fn defaults(modes: &[DefaultMode]) -> Vec<PermissionMode> {
    modes.iter().map(DefaultMode::resolve).collect()
}

fn antigravity_modes(live: &[ProviderPermissionModeOption]) -> Vec<PermissionMode> {
    let mut modes: Vec<PermissionMode> = unique_live(live)
        .into_iter()
        .map(|item| {
            let id = item.id.trim();
            if id.eq_ignore_ascii_case("bypass") || id.eq_ignore_ascii_case("turbo") {
                PermissionMode {
                    description: first_filled([
                        item.description.trim(),
                        ANTIGRAVITY_TURBO.description,
                        "",
                    ]),
                    ..ANTIGRAVITY_TURBO.resolve()
                }
            } else {
                live_mode(item, &ANTIGRAVITY_MODES, None)
            }
        })
        .collect();
    if modes.is_empty() {
        return defaults(&ANTIGRAVITY_MODES);
    }
    if !modes.iter().any(|m| m.is_bypass) {
        modes.push(ANTIGRAVITY_TURBO.resolve());
    }
    modes
}

fn claude_modes(live: &[ProviderPermissionModeOption]) -> Vec<PermissionMode> {
    let modes: Vec<PermissionMode> = unique_live(live)
        .into_iter()
        .map(|item| {
            let id = item.id.trim();
            let is_bypass =
                id.eq_ignore_ascii_case("bypassPermissions") || id.eq_ignore_ascii_case("bypass");
            live_mode(item, &CLAUDE_MODES, is_bypass.then_some("Bypass"))
        })
        .collect();
    if modes.is_empty() {
        defaults(&CLAUDE_MODES)
    } else {
        modes
    }
}

fn is_claude_agent(agent_id: &str, agents: &[AgentStatusView]) -> bool {
    agent_id == "claude"
        || agent_id == "claude-cli"
        || agents
            .iter()
            .find(|a| a.id.trim().to_lowercase() == agent_id)
            .is_some_and(|a| a.transport == "claude_cli")
}

pub fn permission_modes_for_agent(
    agent_id: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
    agents: &[AgentStatusView],
) -> Vec<PermissionMode> {
    let agent_id = if agent_id.is_empty() { "agy" } else { agent_id };
    let normalized = agent_id.trim().to_lowercase();
    if normalized == "agy" {
        return antigravity_modes(
            provider_models.map_or(&[][..], |m| &m.antigravity.permission_modes),
        );
    }
    if is_claude_agent(&normalized, agents) {
        return claude_modes(provider_models.map_or(&[][..], |m| &m.claude_code.permission_modes));
    }
    defaults(&GENERIC_ACP_MODES)
}
