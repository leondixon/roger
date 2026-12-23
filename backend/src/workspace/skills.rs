use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillsResponse {
    pub skills: Vec<SkillInfo>,
    pub workspace_dir: Option<String>,
}

/// Parse an ACP `session/update` payload with `sessionUpdate: "available_commands_update"`.
pub fn parse_available_commands(update: &Value) -> Vec<SkillInfo> {
    let Some(arr) = update.get("availableCommands").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(arr.len());

    for item in arr {
        let Some(raw_name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let name = raw_name.trim().trim_start_matches('/');
        if name.is_empty() {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }

        let description = item
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let argument_hint = item
            .pointer("/input/hint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        out.push(SkillInfo {
            name: name.to_string(),
            description,
            argument_hint,
            source: "acp".to_string(),
            path: None,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_deduplicates_acp_available_commands() {
        let update = json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [
                {
                    "name": "plan",
                    "description": "Plan carefully before executing a task."
                },
                {
                    "name": "/ask-team",
                    "description": "Ask the team for input.",
                    "input": { "hint": "<issue> [topic]" }
                },
                {
                    "name": "browser",
                    "description": "Invoke a browser agent for web tasks."
                },
                {
                    "name": "Browser",
                    "description": "Duplicate entry should be deduplicated."
                },
                {
                    "name": "   ",
                    "description": "Blank names are skipped."
                }
            ]
        });

        let parsed = parse_available_commands(&update);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].name, "plan");
        assert_eq!(parsed[0].description, "Plan carefully before executing a task.");
        assert_eq!(parsed[0].argument_hint, None);
        assert_eq!(parsed[0].source, "acp");

        assert_eq!(parsed[1].name, "ask-team");
        assert_eq!(parsed[1].argument_hint.as_deref(), Some("<issue> [topic]"));

        assert_eq!(parsed[2].name, "browser");
        assert_eq!(parsed[2].description, "Invoke a browser agent for web tasks.");
    }
}
