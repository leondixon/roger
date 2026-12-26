use roger_protocol::{AgentStatusView, OrchStandaloneChat, OrchStandaloneChatStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideChatModelGroup {
    Presets,
    Claude,
    Gemini,
    Other,
}

impl SideChatModelGroup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Presets => "Presets",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Other => "Other models",
        }
    }

    pub const ORDER: [Self; 4] = [Self::Presets, Self::Claude, Self::Gemini, Self::Other];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelBrand {
    Claude,
    Gemini,
    Other,
}

pub fn infer_model_brand(raw: &str) -> ModelBrand {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("claude")
        || lower.contains("sonnet")
        || lower.contains("opus")
        || lower.contains("haiku")
    {
        ModelBrand::Claude
    } else if lower.contains("gemini")
        || lower.contains("agy")
        || lower.contains("neon")
        || lower.contains("helium")
        || lower.contains("hydrogen")
        || lower.contains("carbon")
    {
        ModelBrand::Gemini
    } else {
        ModelBrand::Other
    }
}

pub fn format_model_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let model_part = trimmed
        .split_once("::")
        .map(|(_, m)| m.trim())
        .unwrap_or(trimmed);
    let words: Vec<String> = model_part
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        return model_part.to_string();
    }
    let effort_words = ["Low", "Medium", "High", "Xhigh", "Max"];
    if words.len() >= 2 && effort_words.contains(&words[words.len() - 1].as_str()) {
        let base = words[..words.len() - 1].join(" ");
        let effort = &words[words.len() - 1];
        format!("{base} ({effort})")
    } else {
        words.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideChatModelOption {
    pub value: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub group: SideChatModelGroup,
    pub group_label: String,
    pub brand: ModelBrand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideChatModelDisplay {
    pub label: String,
    pub tag: Option<String>,
    pub brand: ModelBrand,
    pub title: String,
}

/// Builds preset options (Default + optional Fast) plus exact `agent::model` options
/// grouped by provider, while preserving unknown legacy `model_override` values.
pub fn build_side_chat_model_options(
    agents: &[AgentStatusView],
    task_model_label: &str,
    fast_model_label: &str,
    has_fast_model: bool,
    current_value: &str,
) -> Vec<SideChatModelOption> {
    let mut options = Vec::new();
    let mut seen = HashSet::new();

    let mut add = |opt: SideChatModelOption| {
        let key = opt.value.to_ascii_lowercase();
        if seen.insert(key) {
            options.push(opt);
        }
    };

    add(SideChatModelOption {
        value: String::new(),
        label: "Default".to_string(),
        subtitle: (!task_model_label.is_empty()).then(|| task_model_label.to_string()),
        group: SideChatModelGroup::Presets,
        group_label: SideChatModelGroup::Presets.label().to_string(),
        brand: infer_model_brand(task_model_label),
    });

    if has_fast_model || current_value.eq_ignore_ascii_case("fast") {
        add(SideChatModelOption {
            value: "fast".to_string(),
            label: "Fast".to_string(),
            subtitle: (!fast_model_label.is_empty()).then(|| fast_model_label.to_string()),
            group: SideChatModelGroup::Presets,
            group_label: SideChatModelGroup::Presets.label().to_string(),
            brand: infer_model_brand(fast_model_label),
        });
    }

    for agent in agents {
        if !agent.enabled {
            continue;
        }
        let model_id = agent.default_model.trim();
        if model_id.is_empty() {
            continue;
        }
        let value = format!("{}::{model_id}", agent.id);
        let label = format_model_label(model_id);
        let brand = infer_model_brand(&format!("{} {} {model_id}", agent.id, agent.name));
        let group = match brand {
            ModelBrand::Claude => SideChatModelGroup::Claude,
            ModelBrand::Gemini => SideChatModelGroup::Gemini,
            ModelBrand::Other => SideChatModelGroup::Other,
        };
        add(SideChatModelOption {
            value,
            label,
            subtitle: (!agent.name.is_empty()).then(|| agent.name.clone()),
            group,
            group_label: group.label().to_string(),
            brand,
        });
    }

    drop(add);
    let trimmed = current_value.trim();
    if !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase()) {
        let model_part = trimmed
            .split_once("::")
            .map(|(_, m)| m.trim())
            .unwrap_or(trimmed);
        let formatted = {
            let f = format_model_label(model_part);
            if f.is_empty() {
                trimmed.to_string()
            } else {
                f
            }
        };
        let brand = infer_model_brand(&format!("{formatted} {model_part}"));
        options.push(SideChatModelOption {
            value: trimmed.to_string(),
            label: formatted,
            subtitle: None,
            group: SideChatModelGroup::Other,
            group_label: SideChatModelGroup::Other.label().to_string(),
            brand,
        });
    }

    options
}

pub fn resolve_side_chat_model_display(
    model_value: &str,
    options: &[SideChatModelOption],
    task_model_label: &str,
    fast_model_label: &str,
) -> SideChatModelDisplay {
    let trimmed = model_value.trim();
    if trimmed.is_empty() {
        let label = if task_model_label.is_empty() {
            "Default".to_string()
        } else {
            task_model_label.to_string()
        };
        let tag = (!task_model_label.is_empty() && task_model_label != "Default")
            .then(|| "Default".to_string());
        return SideChatModelDisplay {
            title: format!("Model: Default ({label})"),
            label,
            tag,
            brand: infer_model_brand(task_model_label),
        };
    }
    if trimmed.eq_ignore_ascii_case("fast") {
        let label = if fast_model_label.is_empty() {
            "Fast".to_string()
        } else {
            fast_model_label.to_string()
        };
        let tag = (!fast_model_label.is_empty()
            && fast_model_label != "Fast"
            && fast_model_label != "Sub model")
            .then(|| "Fast".to_string());
        return SideChatModelDisplay {
            title: format!("Model: Fast ({label})"),
            label,
            tag,
            brand: infer_model_brand(fast_model_label),
        };
    }
    if let Some(matched) = options
        .iter()
        .find(|opt| opt.value.eq_ignore_ascii_case(trimmed))
    {
        return SideChatModelDisplay {
            title: format!("Model: {}", matched.label),
            label: matched.label.clone(),
            tag: None,
            brand: matched.brand,
        };
    }
    let model_part = trimmed
        .split_once("::")
        .map(|(_, m)| m.trim())
        .unwrap_or(trimmed);
    let fallback = {
        let f = format_model_label(model_part);
        if f.is_empty() {
            trimmed.to_string()
        } else {
            f
        }
    };
    SideChatModelDisplay {
        title: format!("Model: {fallback}"),
        brand: infer_model_brand(&format!("{fallback} {model_part}")),
        label: fallback,
        tag: None,
    }
}

pub fn open_standalone_chats(chats: &[OrchStandaloneChat]) -> Vec<&OrchStandaloneChat> {
    let mut open: Vec<&OrchStandaloneChat> = chats
        .iter()
        .filter(|chat| chat.status == OrchStandaloneChatStatus::Open)
        .collect();
    open.sort_by(|a, b| {
        a.position
            .cmp(&b.position)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    open
}

pub fn archived_standalone_chats(chats: &[OrchStandaloneChat]) -> Vec<&OrchStandaloneChat> {
    let mut archived: Vec<&OrchStandaloneChat> = chats
        .iter()
        .filter(|chat| chat.status == OrchStandaloneChatStatus::Archived)
        .collect();
    archived.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.created_at.cmp(&a.created_at))
    });
    archived
}

pub fn next_standalone_chat_after_discard(
    chats: &[OrchStandaloneChat],
    chat_id: &str,
) -> Option<String> {
    let open = open_standalone_chats(chats);
    let idx = open.iter().position(|c| c.id == chat_id)?;
    if open.len() <= 1 {
        return None;
    }
    if idx > 0 {
        Some(open[idx - 1].id.clone())
    } else {
        Some(open[1].id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_chat(
        id: &str,
        status: OrchStandaloneChatStatus,
        position: i64,
        created_at: &str,
        updated_at: &str,
    ) -> OrchStandaloneChat {
        OrchStandaloneChat {
            id: id.to_string(),
            status,
            position,
            created_at: created_at.to_string(),
            updated_at: updated_at.to_string(),
            ..OrchStandaloneChat::default()
        }
    }

    #[test]
    fn filters_open_and_archived_standalone_chats() {
        let a = make_chat(
            "a",
            OrchStandaloneChatStatus::Open,
            2,
            "2026-01-01T00:00:01Z",
            "",
        );
        let b = make_chat(
            "b",
            OrchStandaloneChatStatus::Open,
            1,
            "2026-01-01T00:00:05Z",
            "",
        );
        let c = make_chat(
            "c",
            OrchStandaloneChatStatus::Open,
            1,
            "2026-01-01T00:00:02Z",
            "",
        );
        let d = make_chat(
            "d",
            OrchStandaloneChatStatus::Discarded,
            0,
            "",
            "2026-01-04T00:00:00Z",
        );
        let e = make_chat(
            "e",
            OrchStandaloneChatStatus::Archived,
            0,
            "",
            "2026-01-01T00:00:00Z",
        );
        let f = make_chat(
            "f",
            OrchStandaloneChatStatus::Archived,
            0,
            "",
            "2026-01-02T00:00:00Z",
        );
        let all = [a, b, c, d, e, f];

        let open_ids: Vec<&str> = open_standalone_chats(&all)
            .into_iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(open_ids, vec!["c", "b", "a"]);

        let arch_ids: Vec<&str> = archived_standalone_chats(&all)
            .into_iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(arch_ids, vec!["f", "e"]);
    }

    #[test]
    fn builds_side_chat_model_options_and_preserves_unknown_override() {
        let agents = vec![
            AgentStatusView {
                id: "claude".to_string(),
                name: "Claude Code".to_string(),
                default_model: "sonnet-high".to_string(),
                enabled: true,
                ..AgentStatusView::default()
            },
            AgentStatusView {
                id: "agy".to_string(),
                name: "Antigravity".to_string(),
                default_model: "neon".to_string(),
                enabled: true,
                ..AgentStatusView::default()
            },
        ];

        let opts = build_side_chat_model_options(
            &agents,
            "Claude Sonnet 5.6 (High)",
            "Claude Haiku 5.5 (Low)",
            true,
            "",
        );
        let vals: Vec<&str> = opts.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(vals, vec!["", "fast", "claude::sonnet-high", "agy::neon"]);
        assert_eq!(opts[2].group, SideChatModelGroup::Claude);
        assert_eq!(opts[3].group, SideChatModelGroup::Gemini);

        let no_fast = build_side_chat_model_options(
            &agents,
            "Gemini 4 Neon",
            "Fast",
            false,
            "custom-agent::my-model-high",
        );
        assert!(!no_fast.iter().any(|o| o.value == "fast"));
        let legacy = no_fast
            .iter()
            .find(|o| o.value == "custom-agent::my-model-high")
            .unwrap();
        assert_eq!(legacy.label, "My Model (High)");

        let def_disp = resolve_side_chat_model_display("", &no_fast, "Gemini 4 Neon", "Fast");
        assert_eq!(def_disp.label, "Gemini 4 Neon");
        assert_eq!(def_disp.tag.as_deref(), Some("Default"));
        assert_eq!(def_disp.brand, ModelBrand::Gemini);

        let exact_disp = resolve_side_chat_model_display(
            "claude::sonnet-high",
            &no_fast,
            "Gemini 4 Neon",
            "Fast",
        );
        assert_eq!(exact_disp.label, "Sonnet (High)");
        assert_eq!(exact_disp.tag, None);
        assert_eq!(exact_disp.brand, ModelBrand::Claude);
    }
}
