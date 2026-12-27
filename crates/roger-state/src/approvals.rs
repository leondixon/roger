use roger_core::PermissionTier;
use roger_protocol::{PermissionOption, PermissionRequestEvent};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalScope {
    Session,
    Always,
}

/// why: a standing answer covers one exact action in one project only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRule {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub tool_key: String,
    pub label: String,
    pub scope: ApprovalScope,
    pub created_at: String,
}

impl ApprovalRule {
    pub fn covers(&self, project_id: &str, tool_key: &str) -> bool {
        self.project_id == project_id && self.tool_key == tool_key
    }
}

fn has_word(text: &str, words: &[&str]) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| words.contains(&word))
}

/// why: an option naming "session" is the session tier even when its ACP kind is `allow_always`.
pub fn classify_permission_option(option: &PermissionOption) -> PermissionTier {
    let kind = option.kind.trim().to_lowercase();
    let text = format!("{} {}", option.option_id, option.name).to_lowercase();
    if kind.starts_with("reject") || kind == "deny" || kind == "cancel" {
        PermissionTier::Deny
    } else if text.contains("session") {
        PermissionTier::Session
    } else if kind == "allow_always" {
        PermissionTier::Always
    } else if kind.starts_with("allow") {
        PermissionTier::Once
    } else if has_word(&text, &["deny", "reject", "decline", "cancel"]) {
        PermissionTier::Deny
    } else if has_word(&text, &["always"]) {
        PermissionTier::Always
    } else {
        PermissionTier::Once
    }
}

pub fn option_for_tier(
    options: &[PermissionOption],
    tier: PermissionTier,
) -> Option<&PermissionOption> {
    options
        .iter()
        .find(|option| classify_permission_option(option) == tier)
}

// why: allow-once comes first because the backend treats an `allow_always` answer as a blanket
// allow for the whole agent session, which is broader than the rule the user saved.
pub fn pick_rule_option(options: &[PermissionOption]) -> Option<&PermissionOption> {
    [
        PermissionTier::Once,
        PermissionTier::Session,
        PermissionTier::Always,
    ]
    .into_iter()
    .find_map(|tier| option_for_tier(options, tier))
}

/// why: matching kind and exact title keeps "Always allow" from widening to every such command.
pub fn approval_tool_key(request: &PermissionRequestEvent) -> String {
    let kind = if request.kind.is_empty() {
        "tool".to_string()
    } else {
        request.kind.trim().to_lowercase()
    };
    let kind = if kind.is_empty() { "tool" } else { &kind };
    let title = request
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    format!("{kind}:{title}")
}

pub fn find_approval_rule<'a>(
    rules: &'a [ApprovalRule],
    project_id: &str,
    tool_key: &str,
) -> Option<&'a ApprovalRule> {
    rules.iter().find(|rule| rule.covers(project_id, tool_key))
}

/// why: replaces any other rule for the same project and action.
pub fn upsert_approval_rule(rules: &mut Vec<ApprovalRule>, rule: ApprovalRule) {
    rules.retain(|existing| !existing.covers(&rule.project_id, &rule.tool_key));
    rules.push(rule);
}
