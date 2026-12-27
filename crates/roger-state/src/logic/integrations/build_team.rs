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
