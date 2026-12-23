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

#[cfg(test)]
mod tests {
    use super::*;

    fn team(lead: &str, writer: &str) -> Option<BuildTeam> {
        Some(BuildTeam {
            lead: lead.to_string(),
            writer: writer.to_string(),
        })
    }

    fn builder(model: &str, effort: &str) -> ClaudeBuilder {
        ClaudeBuilder {
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    #[test]
    fn parses_new_and_legacy_team_ids() {
        assert_eq!(
            BuildTeam::parse(" Orchestrator:gemini-4-neon-high+gemini-helium-high "),
            team("gemini-4-neon-high", "gemini-helium-high")
        );
        assert_eq!(
            BuildTeam::parse("orchestrator:fable-high+haiku-low"),
            team("fable-high", "haiku-low")
        );
        assert_eq!(BuildTeam::parse("opus-orchestrator"), team("opus-high", "sonnet-high"));
        assert_eq!(BuildTeam::parse("opus-orchestrator-max"), team("opus-max", "sonnet-high"));
        assert_eq!(
            BuildTeam::parse("claude:opus-orchestrator-low"),
            team("opus-low", "sonnet-high")
        );
        for raw in [
            "",
            "opus-high",
            "opus-orchestratorx",
            "orchestrator:",
            "orchestrator:opus-high",
            "orchestrator:+sonnet-high",
            "orchestrator:opus-high+ ",
            "gemini-pro-orchestrator-neon",
        ] {
            assert_eq!(BuildTeam::parse(raw), None, "{raw}");
        }
        assert_eq!(lead_model("opus-orchestrator-high"), "opus-high");
        assert_eq!(lead_model(" gemini-pro-orchestrator-neon "), "gemini-pro-orchestrator-neon");
    }

    #[test]
    fn a_team_knows_which_engines_it_needs() {
        let parsed = |raw| BuildTeam::parse(raw).unwrap();
        let mixed = parsed("orchestrator:opus-high+gemini-helium-high");
        assert_eq!((mixed.lead_agent(), mixed.writer_agent()), ("claude", "agy"));
        assert!(mixed.is_mixed());
        let other_way = parsed("orchestrator:neon+claude-sonnet-5-6-high");
        assert_eq!((other_way.lead_agent(), other_way.writer_agent()), ("agy", "claude"));
        assert!(other_way.is_mixed());
        assert!(!parsed("orchestrator:fable-high+haiku-low").is_mixed());
        assert!(!parsed("orchestrator:gemini-4-neon-high+gemini-helium-high").is_mixed());
        assert_eq!(agent_for_model("gemini-pro-orchestrator-neon"), Some("agy"));
        assert_eq!(agent_for_model("claude:opus"), Some("claude"));
        assert_eq!(agent_for_model("mock-default"), None);
    }

    #[test]
    fn a_direct_build_goes_to_the_writer() {
        let build = |model| direct_build("claude", model);
        let pair = |agent: &str, model: &str| (agent.to_string(), model.to_string());
        assert_eq!(build("opus-orchestrator-high"), pair("claude", "sonnet-high"));
        assert_eq!(
            build("orchestrator:fable-high+haiku-low"),
            pair("claude", "haiku-low")
        );
        assert_eq!(
            build("orchestrator:gemini-4-neon-high+gemini-helium-high"),
            pair("agy", "gemini-helium-high")
        );
        assert_eq!(
            build("orchestrator:opus-high+gemini-helium-high"),
            pair("agy", "gemini-helium-high")
        );
        assert_eq!(build("sonnet-high"), pair("claude", "sonnet-high"));
    }

    #[test]
    fn the_builder_follows_the_team_or_the_saved_build_setting() {
        let haiku = "orchestrator:opus-high+haiku-low";
        let sonnet = ClaudeBuilder::default();
        assert_eq!(claude_builder_for(haiku, None), builder("haiku", "low"));
        assert_eq!(claude_builder_for("opus-high", Some(haiku)), builder("haiku", "low"));
        assert_eq!(claude_builder_for("opus-high", None), sonnet);
        assert_eq!(claude_builder_for("opus-orchestrator-high", Some(haiku)), sonnet);
        assert_eq!(
            claude_builder_for("orchestrator:opus-high+gemini-helium-high", Some(haiku)),
            sonnet
        );
        assert_eq!(
            claude_builder_for("orchestrator:opus-high+fable", None),
            builder("fable", "high")
        );
    }

    #[test]
    fn only_a_claude_team_with_another_writer_needs_a_new_session() {
        let live = ClaudeBuilder::default();
        assert!(!builder_allows_reuse("orchestrator:opus-high+haiku-low", &live));
        assert!(builder_allows_reuse("orchestrator:opus-high+sonnet-high", &live));
        assert!(builder_allows_reuse("opus-orchestrator-high", &live));
        let haiku = builder("haiku", "low");
        assert!(!builder_allows_reuse("opus-orchestrator-high", &haiku));
        assert!(builder_allows_reuse("opus-high", &haiku));
        assert!(builder_allows_reuse("orchestrator:opus-high+gemini-helium-high", &haiku));
    }
}
