use super::text::{contains_any_word, starts_with_ignore_case};

pub const CLAUDE_AGENT: &str = "claude";
pub const ANTIGRAVITY_AGENT: &str = "agy";

const PREFIX: &str = "orchestrator:";
const LEGACY_PREFIX: &str = "opus-orchestrator";
const LEGACY_WRITER: &str = "sonnet-high";
const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildTeam {
    pub lead: String,
    pub writer: String,
}

fn effort_after<'a>(lower: &'a str, prefix: &str) -> Option<&'a str> {
    lower
        .strip_prefix(prefix)
        .filter(|effort| EFFORTS.contains(effort))
}

fn legacy_effort(id: &str) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    if lower == LEGACY_PREFIX {
        return Some("high".to_string());
    }
    effort_after(&lower, "opus-orchestrator-").map(str::to_string)
}

pub fn parse_build_team(model: &str) -> Option<BuildTeam> {
    let id = model.trim();
    if let Some(effort) = legacy_effort(id) {
        return Some(BuildTeam {
            lead: format!("opus-{effort}"),
            writer: LEGACY_WRITER.to_string(),
        });
    }
    if !starts_with_ignore_case(id, PREFIX) {
        return None;
    }
    let (lead, writer) = id[PREFIX.len()..].split_once('+')?;
    let (lead, writer) = (lead.trim(), writer.trim());
    (!lead.is_empty() && !writer.is_empty() && !writer.contains('+')).then(|| BuildTeam {
        lead: lead.to_string(),
        writer: writer.to_string(),
    })
}

pub fn encode_build_team(lead: &str, writer: &str) -> String {
    let (lead, writer) = (lead.trim(), writer.trim());
    // why: Saved settings and "Changed" badges predate teams, so this pair keeps its original id.
    if writer.eq_ignore_ascii_case(LEGACY_WRITER) {
        if let Some(effort) = effort_after(&lead.to_ascii_lowercase(), "opus-") {
            return format!("{LEGACY_PREFIX}-{effort}");
        }
    }
    format!("{PREFIX}{lead}+{writer}")
}

// why: Antigravity lists Claude models too, but every Claude model is run by Claude Code.
pub fn agent_for_model(model: &str) -> &'static str {
    if contains_any_word(model, &["claude", "fable", "opus", "sonnet", "haiku"]) {
        CLAUDE_AGENT
    } else {
        ANTIGRAVITY_AGENT
    }
}

pub fn team_agents<'a>(agent: &'a str, model: &str) -> Vec<&'a str> {
    match parse_build_team(model) {
        Some(team) => vec![agent, agent_for_model(&team.writer)],
        None => vec![agent],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEON_TEAM: &str = "orchestrator:gemini-neon-high+gemini-helium-high";
    const MIXED_TEAM: &str = "orchestrator:gemini-neon-high+sonnet-high";

    fn team(lead: &str, writer: &str) -> Option<BuildTeam> {
        Some(BuildTeam {
            lead: lead.into(),
            writer: writer.into(),
        })
    }

    #[test]
    fn parses_teams_including_ids_saved_before_teams() {
        assert_eq!(
            parse_build_team(" Orchestrator:gemini-neon-high + gemini-helium-high "),
            team("gemini-neon-high", "gemini-helium-high")
        );
        assert_eq!(
            parse_build_team("opus-orchestrator"),
            team("opus-high", "sonnet-high")
        );
        assert_eq!(
            parse_build_team("opus-orchestrator-max"),
            team("opus-max", "sonnet-high")
        );
        for id in [
            "opus-high",
            "gemini-pro-orchestrator-neon",
            "orchestrator:+sonnet-high",
            "orchestrator:opus-high+",
            "orchestrator:opus-high",
            "",
        ] {
            assert_eq!(parse_build_team(id), None, "{id}");
        }
    }

    #[test]
    fn round_trips_keeping_one_id_for_opus_with_a_sonnet_high_writer() {
        assert_eq!(
            encode_build_team("opus-medium", "sonnet-high"),
            "opus-orchestrator-medium"
        );
        assert_eq!(
            encode_build_team("opus-high", "sonnet-low"),
            "orchestrator:opus-high+sonnet-low"
        );
        assert_eq!(
            encode_build_team("gemini-neon-high", "gemini-helium-high"),
            NEON_TEAM
        );
        for id in ["opus-orchestrator-low", NEON_TEAM, MIXED_TEAM] {
            let team = parse_build_team(id).unwrap();
            assert_eq!(encode_build_team(&team.lead, &team.writer), id);
        }
    }

    #[test]
    fn routes_every_claude_model_to_claude_code() {
        for model in ["opus-high", "claude-sonnet-5-6", "haiku", "fable-max"] {
            assert_eq!(agent_for_model(model), "claude");
        }
        assert_eq!(agent_for_model("gemini-helium-high"), "agy");
    }
}
