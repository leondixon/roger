use crate::logic::integrations::build_team::{agent_for_model, parse_build_team};
use crate::logic::integrations::models::{
    format_task_model_label, short_model_name, STAGE2_ORCHESTRATOR_NEON_MODEL,
};
use roger_protocol::IntegrationsModelsResponse;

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
