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

/// None while every attached agent is up to date.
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

#[cfg(test)]
mod tests {
    use super::super::testing::merge;
    use super::*;
    use serde_json::{json, Value};

    fn component(name: &str, installed: &str, latest: &str) -> Value {
        json!({
            "name": name,
            "installed_version": installed,
            "latest_version": latest,
            "update_available": true
        })
    }

    fn claude(patch: Value) -> AgentUpdateInfo {
        let mut value = json!({
            "id": "claude", "name": "Claude Code", "brand": "claude", "attached": true,
            "installed_version": "2.1.341", "latest_version": "2.1.348", "update_available": true
        });
        merge(&mut value, patch);
        serde_json::from_value(value).unwrap()
    }

    fn antigravity(update_available: bool) -> AgentUpdateInfo {
        claude(json!({
            "id": "agy", "name": "Antigravity", "brand": "gemini",
            "update_available": update_available,
            "components": [component("agy", "1.5.28", "1.5.30")]
        }))
    }

    fn current_claude() -> AgentUpdateInfo {
        claude(json!({ "update_available": false }))
    }

    #[test]
    fn shows_nothing_unless_an_attached_agent_has_an_update() {
        assert_eq!(derive_agent_update_display(&[], false), None);
        let current = [current_claude(), antigravity(false)];
        assert_eq!(derive_agent_update_display(&current, false), None);
        let unattached = [claude(json!({ "attached": false }))];
        assert_eq!(derive_agent_update_display(&unattached, false), None);
    }

    #[test]
    fn shows_only_the_brand_that_has_an_update() {
        let acp = json!({ "components": [component("claude-agent-acp", "0.117.0", "0.118.0")] });
        let agents = [claude(acp), antigravity(false)];
        let display = derive_agent_update_display(&agents, false).unwrap();
        assert_eq!(display.brands, [UpdateBrand::Claude]);
        assert_eq!(display.label, "Update available");
        assert_eq!(
            display.tooltip,
            "Claude ACP 0.117.0 → 0.118.0 — Click to update"
        );

        let agents = [current_claude(), antigravity(true)];
        let display = derive_agent_update_display(&agents, false).unwrap();
        assert_eq!(display.brands, [UpdateBrand::Gemini]);
        assert_eq!(
            display.tooltip,
            "Antigravity 1.5.28 → 1.5.30 — Click to update"
        );
    }

    #[test]
    fn claude_comes_before_gemini_whatever_the_input_order() {
        let agents = [antigravity(true), claude(json!({}))];
        let display = derive_agent_update_display(&agents, false).unwrap();
        assert_eq!(display.brands, [UpdateBrand::Claude, UpdateBrand::Gemini]);
        let details = "Claude Code 2.1.341 → 2.1.348 · Antigravity 1.5.28 → 1.5.30";
        assert_eq!(display.tooltip, format!("{details} — Click to update"));
        assert_eq!(
            display.aria_label,
            format!("Update available for Claude Code and Antigravity. {details}")
        );
    }

    #[test]
    fn says_when_an_update_is_running() {
        let agents = [claude(json!({}))];
        let display = derive_agent_update_display(&agents, true).unwrap();
        assert_eq!(display.label, "Updating…");
        assert_eq!(display.tooltip, "Updating Claude Code…");
    }

    #[test]
    fn lists_every_outdated_component() {
        let agent = claude(json!({ "components": [
            component("claude-agent-acp", "0.117.0", "0.118.0"),
            component("claude", "2.1.341", "2.1.348"),
        ] }));
        assert_eq!(
            format_agent_update_line(&agent),
            "Claude ACP 0.117.0 → 0.118.0, Claude Code 2.1.341 → 2.1.348"
        );
    }

    #[test]
    fn a_missing_version_is_left_out() {
        let line = |patch| format_agent_update_line(&claude(patch));
        assert_eq!(
            line(json!({ "installed_version": null })),
            "Claude Code → 2.1.348"
        );
        assert_eq!(
            line(json!({ "latest_version": null })),
            "Claude Code update available"
        );
    }

    fn outcome(name: &str, version: Option<&str>, error: Option<&str>) -> AgentUpdateOutcome {
        AgentUpdateOutcome {
            name: name.into(),
            success: error.is_none(),
            new_version: version.map(str::to_owned),
            detail: error.unwrap_or("Updated").into(),
            ..Default::default()
        }
    }

    #[test]
    fn summarizes_what_was_updated_and_what_failed() {
        let summary = |outcomes: &[AgentUpdateOutcome]| {
            let notice = summarize_update_outcomes(outcomes);
            (notice.variant, notice.message)
        };
        let claude = outcome("Claude Code", Some("2.1.348"), None);
        let failed = outcome("Antigravity", None, Some("network error"));
        assert_eq!(
            summary(&[]),
            (
                ToastVariant::Info,
                "All attached ACP agents are up to date".into()
            )
        );
        assert_eq!(
            summary(&[claude.clone(), outcome("Antigravity", Some("1.5.32"), None)]),
            (
                ToastVariant::Success,
                "Updated Claude Code (2.1.348) & Antigravity (1.5.32)".into()
            )
        );
        assert_eq!(
            summary(&[outcome("Claude Code", None, Some("npm install failed"))]),
            (
                ToastVariant::Error,
                "Update failed — Claude Code: npm install failed".into()
            )
        );
        assert_eq!(
            summary(&[claude, failed]),
            (
                ToastVariant::Error,
                "Updated Claude Code, but failed: Antigravity: network error".into()
            )
        );
    }
}
