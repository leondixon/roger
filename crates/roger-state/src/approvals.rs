use roger_core::PermissionTier;
use roger_protocol::{PermissionOption, PermissionRequestEvent};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalScope {
    Session,
    Always,
}

/// A standing answer to one exact action in one project.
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

/// ACP option kinds are `allow_once | allow_always | reject_once | reject_always`. An option whose
/// id or name mentions "session" is the session tier even when its kind is `allow_always`.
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

/// The option that answers a request covered by a rule.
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

/// Rules match on tool kind and exact title, such as `execute:run npm test`, so "Always allow"
/// never widens to every command of that kind.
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

/// Adds a rule in place of any other for the same project and action.
pub fn upsert_approval_rule(rules: &mut Vec<ApprovalRule>, rule: ApprovalRule) {
    rules.retain(|existing| !existing.covers(&rule.project_id, &rule.tool_key));
    rules.push(rule);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, name: &str, kind: &str) -> PermissionOption {
        PermissionOption {
            option_id: id.into(),
            name: name.into(),
            kind: kind.into(),
        }
    }

    fn acp_options() -> Vec<PermissionOption> {
        vec![
            option("allow_always", "Always Allow", "allow_always"),
            option("allow", "Allow", "allow_once"),
            option("reject", "Reject", "reject_once"),
        ]
    }

    fn request(kind: &str, title: &str) -> PermissionRequestEvent {
        PermissionRequestEvent {
            kind: kind.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    fn rule(project_id: &str, tool_key: &str, id: &str) -> ApprovalRule {
        ApprovalRule {
            id: id.into(),
            project_id: project_id.into(),
            project_name: "Repo".into(),
            tool_key: tool_key.into(),
            label: id.into(),
            scope: ApprovalScope::Always,
            created_at: String::new(),
        }
    }

    #[test]
    fn acp_kinds_map_to_tiers() {
        let tiers: Vec<_> = acp_options()
            .iter()
            .map(classify_permission_option)
            .collect();
        assert_eq!(
            tiers,
            [
                PermissionTier::Always,
                PermissionTier::Once,
                PermissionTier::Deny
            ]
        );
        assert_eq!(
            classify_permission_option(&option("r", "No", "reject_always")),
            PermissionTier::Deny
        );
        assert_eq!(
            classify_permission_option(&option(
                "allow_session",
                "Allow for this session",
                "allow_always"
            )),
            PermissionTier::Session
        );
    }

    #[test]
    fn unknown_kinds_fall_back_to_the_option_text() {
        let tier = |name| classify_permission_option(&option("x", name, ""));
        assert_eq!(tier("Deny"), PermissionTier::Deny);
        assert_eq!(tier("Always"), PermissionTier::Always);
        assert_eq!(tier("OK"), PermissionTier::Once);
    }

    #[test]
    fn rules_answer_with_the_narrowest_allow() {
        let options = acp_options();
        assert_eq!(pick_rule_option(&options).unwrap().option_id, "allow");
        let without_once = [options[0].clone(), options[2].clone()];
        assert_eq!(
            pick_rule_option(&without_once).unwrap().option_id,
            "allow_always"
        );
        assert!(pick_rule_option(&options[2..]).is_none());
    }

    #[test]
    fn tool_keys_ignore_case_and_spacing() {
        assert_eq!(
            approval_tool_key(&request("execute", "Run  npm test")),
            "execute:run npm test"
        );
        assert_eq!(approval_tool_key(&request("", "X")), "tool:x");
    }

    #[test]
    fn a_rule_covers_one_project_and_one_action() {
        let rules = [rule("p1", "execute:run npm test", "a")];
        assert!(find_approval_rule(&rules, "p1", "execute:run npm test").is_some());
        assert!(find_approval_rule(&rules, "p2", "execute:run npm test").is_none());
        assert!(find_approval_rule(&rules, "", "execute:run npm test").is_none());
        assert!(find_approval_rule(&rules, "p1", "execute:rm -rf /").is_none());
    }

    #[test]
    fn a_new_rule_replaces_its_twin() {
        let mut rules = vec![rule("p1", "k", "a"), rule("p2", "k", "other")];
        upsert_approval_rule(&mut rules, rule("p1", "k", "b"));
        let ids: Vec<_> = rules.iter().map(|rule| rule.id.as_str()).collect();
        assert_eq!(ids, ["other", "b"]);
    }
}
