use crate::logic::integrations::build_team::{agent_for_model, parse_build_team};
use crate::logic::integrations::models::{
    format_task_model_label, short_model_name, STAGE2_ORCHESTRATOR_NEON_MODEL,
};
use roger_protocol::IntegrationsModelsResponse;

/// How a build choice is explained, by where the text is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildDescription {
    pub window: String,
    pub settings: String,
    pub name: String,
    pub card_title: String,
    pub card_description: String,
}

impl BuildDescription {
    fn new(name: String, window: String, card_description: String) -> Self {
        Self {
            settings: window.clone(),
            window,
            card_title: format!("Build with {name}"),
            name,
            card_description,
        }
    }
}

pub fn describe_build(
    model: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> BuildDescription {
    let model = model.trim();
    if model.eq_ignore_ascii_case(STAGE2_ORCHESTRATOR_NEON_MODEL) {
        return BuildDescription::new(
            "Neon + Helium".into(),
            "Neon leads and Helium writes the code, using Antigravity's own orchestrator.".into(),
            "Neon plans the work and Helium writes the code, in one Antigravity session.".into(),
        );
    }
    let Some(team) = parse_build_team(model) else {
        let short = short_model_name(model);
        let solo = if short == model { "This model" } else { &short };
        return BuildDescription::new(
            format_task_model_label(model, provider_models),
            format!("{solo} writes the code itself, with or without a plan."),
            format!("{solo} writes the code itself in this thread."),
        );
    };

    let lead = short_model_name(&team.lead);
    let writer = short_model_name(&team.writer);
    let (mut window, mut card) = if lead == writer {
        (
            format!("One {lead} leads approved plans and other {lead} agents write the code."),
            format!("One {lead} splits the plan, other {lead} agents write the code, and the lead audits it before review."),
        )
    } else {
        (
            format!("{lead} leads approved plans and {writer} writes the code."),
            format!("{lead} splits the plan, {writer} writes the code, and {lead} audits it before review."),
        )
    };
    if agent_for_model(&team.lead) != agent_for_model(&team.writer) {
        window += &format!(" {writer} runs in its own threads and Roger merges the work back.");
        card += " Each writer runs in its own thread.";
    }
    let settings = format!("{window} Builds without a plan go straight to {writer}.");
    BuildDescription {
        settings,
        ..BuildDescription::new(format!("{lead} + {writer}"), window, card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_a_team() {
        let build = describe_build("opus-orchestrator-high", None);
        assert_eq!(
            build.window,
            "Opus leads approved plans and Sonnet writes the code."
        );
        assert_eq!(build.settings, "Opus leads approved plans and Sonnet writes the code. Builds without a plan go straight to Sonnet.");
        assert_eq!(build.name, "Opus + Sonnet");
        assert_eq!(build.card_title, "Build with Opus + Sonnet");
        assert_eq!(
            build.card_description,
            "Opus splits the plan, Sonnet writes the code, and Opus audits it before review."
        );
    }

    #[test]
    fn describes_one_model_leading_and_writing() {
        let build = describe_build("orchestrator:gemini-neon-high+gemini-neon-low", None);
        assert_eq!(
            build.window,
            "One Neon leads approved plans and other Neon agents write the code."
        );
        assert_eq!(build.card_title, "Build with Neon + Neon");
        assert_eq!(build.card_description, "One Neon splits the plan, other Neon agents write the code, and the lead audits it before review.");
    }

    #[test]
    fn describes_a_team_from_two_agents() {
        let build = describe_build("orchestrator:gemini-neon-high+sonnet-high", None);
        assert_eq!(build.window, "Neon leads approved plans and Sonnet writes the code. Sonnet runs in its own threads and Roger merges the work back.");
        assert_eq!(build.card_description, "Neon splits the plan, Sonnet writes the code, and Neon audits it before review. Each writer runs in its own thread.");
    }

    #[test]
    fn describes_the_built_in_orchestrator() {
        let build = describe_build(" gemini-pro-orchestrator-neon ", None);
        let window = "Neon leads and Helium writes the code, using Antigravity's own orchestrator.";
        assert_eq!(
            (build.window.as_str(), build.settings.as_str()),
            (window, window)
        );
        assert_eq!(build.card_title, "Build with Neon + Helium");
        assert_eq!(
            build.card_description,
            "Neon plans the work and Helium writes the code, in one Antigravity session."
        );
    }

    #[test]
    fn describes_a_lead_that_writes_the_code_itself() {
        let build = describe_build("opus-high", None);
        assert_eq!(
            build.window,
            "Opus writes the code itself, with or without a plan."
        );
        assert_eq!(build.settings, build.window);
        assert_eq!(build.card_title, "Build with Claude Opus (High)");
        assert_eq!(
            build.card_description,
            "Opus writes the code itself in this thread."
        );
        let unknown = describe_build("gpt-5-codex", None);
        assert_eq!(
            unknown.window,
            "This model writes the code itself, with or without a plan."
        );
    }
}
