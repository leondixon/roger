use super::providers::split_claude_model_and_effort;

const TEAM_PREFIX: &str = "orchestrator:";
const LEGACY_TEAM: &str = "opus-orchestrator";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildTeam {
    pub lead: String,
    pub writer: String,
}

impl BuildTeam {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let trimmed = trimmed.strip_prefix("claude:").unwrap_or(trimmed).trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with(TEAM_PREFIX) {
            let (lead, writer) = trimmed[TEAM_PREFIX.len()..].split_once('+')?;
            let (lead, writer) = (lead.trim(), writer.trim());
            return (!lead.is_empty() && !writer.is_empty()).then(|| Self {
                lead: lead.to_string(),
                writer: writer.to_string(),
            });
        }
        let lead = match lower.strip_prefix(LEGACY_TEAM)? {
            "" => "opus-high".to_string(),
            effort if effort.starts_with('-') => format!("opus{effort}"),
            _ => return None,
        };
        Some(Self {
            lead,
            writer: "sonnet-high".to_string(),
        })
    }

    pub fn lead_agent(&self) -> &'static str {
        agent_for_model(&self.lead).unwrap_or("agy")
    }

    pub fn writer_agent(&self) -> &'static str {
        agent_for_model(&self.writer).unwrap_or("agy")
    }

    pub fn is_mixed(&self) -> bool {
        self.lead_agent() != self.writer_agent()
    }
}

pub fn lead_model(raw: &str) -> String {
    BuildTeam::parse(raw).map_or_else(|| raw.trim().to_string(), |team| team.lead)
}

pub fn agent_for_model(model: &str) -> Option<&'static str> {
    let lower = model.trim().to_ascii_lowercase();
    if lower.starts_with("gemini-")
        || matches!(lower.as_str(), "neon" | "carbon" | "helium" | "hydrogen")
    {
        return Some("agy");
    }
    ["claude", "opus", "sonnet", "haiku", "fable"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        .then_some("claude")
}

pub fn direct_build(agent: &str, model: &str) -> (String, String) {
    match BuildTeam::parse(model) {
        Some(team) => (team.writer_agent().to_string(), team.writer),
        None => (agent.to_string(), model.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeBuilder {
    pub model: String,
    pub effort: String,
}

impl Default for ClaudeBuilder {
    fn default() -> Self {
        Self {
            model: "sonnet".to_string(),
            effort: "high".to_string(),
        }
    }
}

fn claude_team_builder(raw: &str) -> Option<ClaudeBuilder> {
    let team = BuildTeam::parse(raw)
        .filter(|team| team.lead_agent() == "claude" && team.writer_agent() == "claude")?;
    let (model, effort) = split_claude_model_and_effort(&team.writer);
    Some(ClaudeBuilder {
        model,
        effort: effort.unwrap_or_else(|| ClaudeBuilder::default().effort),
    })
}

/// why: A thread keeps one session from planning into building, so while it plans the builder comes
/// from the saved Build setting.
pub fn claude_builder_for(own_model: &str, saved_build_model: Option<&str>) -> ClaudeBuilder {
    let planned = saved_build_model.filter(|_| BuildTeam::parse(own_model).is_none());
    claude_team_builder(planned.unwrap_or(own_model)).unwrap_or_default()
}

pub fn builder_allows_reuse(own_model: &str, live: &ClaudeBuilder) -> bool {
    claude_team_builder(own_model).is_none_or(|wanted| wanted == *live)
}
