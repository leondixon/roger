use super::toast::{ToastNotice, ToastVariant};
use roger_protocol::{AgentComponentUpdate, AgentUpdateInfo, AgentUpdateOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UpdateBrand {
    Claude,
    Gemini,
}

impl UpdateBrand {
    fn of(agent: &AgentUpdateInfo) -> Option<Self> {
        match agent.brand.as_str() {
            "claude" => Some(Self::Claude),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentUpdateDisplay<'a> {
    pub outdated: Vec<&'a AgentUpdateInfo>,
    pub brands: Vec<UpdateBrand>,
    pub label: &'static str,
    pub tooltip: String,
    pub aria_label: String,
}

fn component_name<'a>(agent: &'a AgentUpdateInfo, component: &AgentComponentUpdate) -> &'a str {
    match component.name.as_str() {
        "claude-agent-acp" => "Claude ACP",
        "claude" => "Claude Code",
        "agy" => "Antigravity",
        _ => &agent.name,
    }
}

fn version_change(installed: &Option<String>, latest: &Option<String>) -> String {
    let set = |version: &Option<String>| version.clone().filter(|version| !version.is_empty());
    match (set(installed), set(latest)) {
        (Some(installed), Some(latest)) => format!("{installed} → {latest}"),
        (None, Some(latest)) => format!("→ {latest}"),
        (_, None) => "update available".into(),
    }
}

pub fn format_agent_update_line(agent: &AgentUpdateInfo) -> String {
    let components: Vec<_> = agent
        .components
        .iter()
        .filter(|component| component.update_available)
        .map(|component| {
            let change = version_change(&component.installed_version, &component.latest_version);
            format!("{} {change}", component_name(agent, component))
        })
        .collect();
    if components.is_empty() {
        let change = version_change(&agent.installed_version, &agent.latest_version);
        return format!("{} {change}", agent.name);
    }
    components.join(", ")
}

fn join<T>(items: &[T], separator: &str, text: impl Fn(&T) -> String) -> String {
    items.iter().map(text).collect::<Vec<_>>().join(separator)
}

pub fn derive_agent_update_display(
    agents: &[AgentUpdateInfo],
    updating: bool,
) -> Option<AgentUpdateDisplay<'_>> {
    let mut outdated: Vec<_> = agents
        .iter()
        .filter(|agent| agent.attached && agent.update_available)
        .collect();
    if outdated.is_empty() {
        return None;
    }
    outdated.sort_by_key(|agent| {
        let brand = UpdateBrand::of(agent);
        (brand.is_none(), brand)
    });
    let mut brands: Vec<_> = outdated
        .iter()
        .filter_map(|agent| UpdateBrand::of(agent))
        .collect();
    brands.dedup();

    let names = join(&outdated, " and ", |agent| agent.name.clone());
    let details = join(&outdated, " · ", |agent| format_agent_update_line(agent));
    let (label, tooltip, aria_label) = if updating {
        (
            "Updating…",
            format!("Updating {names}…"),
            format!("Updating {names}"),
        )
    } else {
        (
            "Update available",
            format!("{details} — Click to update"),
            format!("Update available for {names}. {details}"),
        )
    };
    Some(AgentUpdateDisplay {
        outdated,
        brands,
        label,
        tooltip,
        aria_label,
    })
}

pub fn summarize_update_outcomes(outcomes: &[AgentUpdateOutcome]) -> ToastNotice {
    let (succeeded, failed): (Vec<_>, Vec<_>) =
        outcomes.iter().partition(|outcome| outcome.success);
    let errors = join(&failed, " · ", |outcome| {
        format!("{}: {}", outcome.name, outcome.detail)
    });
    let (variant, message) = match (succeeded.is_empty(), failed.is_empty()) {
        (true, true) => (
            ToastVariant::Info,
            "All attached ACP agents are up to date".into(),
        ),
        (false, true) => {
            let updated = join(&succeeded, " & ", |outcome| match &outcome.new_version {
                Some(version) if !version.is_empty() => format!("{} ({version})", outcome.name),
                _ => outcome.name.clone(),
            });
            (ToastVariant::Success, format!("Updated {updated}"))
        }
        (true, false) => (ToastVariant::Error, format!("Update failed — {errors}")),
        (false, false) => {
            let updated = join(&succeeded, " & ", |outcome| outcome.name.clone());
            let message = format!("Updated {updated}, but failed: {errors}");
            (ToastVariant::Error, message)
        }
    };
    ToastNotice::new(variant, message)
}
