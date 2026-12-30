use crate::logic::integrations::models::format_task_model_label;
use roger_protocol::{IntegrationsModelsResponse, ModelChange, ModelChangeCause};

pub fn is_visible_switch(change: &ModelChange) -> bool {
    change.applied
        && (change.from_agent_id != change.to_agent_id || change.from_model != change.to_model)
}

pub fn model_at<'a>(changes: &'a [ModelChange], at: &str, fallback: &'a str) -> &'a str {
    let applied = || changes.iter().filter(|change| change.applied);
    applied()
        .rev()
        .find(|change| change.created_at.as_str() <= at)
        .map(|change| change.to_model.as_str())
        .or_else(|| applied().next().map(|change| change.from_model.as_str()))
        .unwrap_or(fallback)
}

pub fn switch_line(change: &ModelChange, models: Option<&IntegrationsModelsResponse>) -> String {
    let from = format_task_model_label(&change.from_model, models);
    let to = format_task_model_label(&change.to_model, models);
    let line = format!("Switched from {from} to {to}");
    match change.cause {
        ModelChangeCause::ProviderLimit => format!("{line} — {from} hit its limit"),
        ModelChangeCause::LimitCleared => format!("{line} — limit reset"),
        ModelChangeCause::Escalation => format!("{line} — after failed checks"),
        ModelChangeCause::PlanApproval => format!("{line} — picked on the plan"),
        ModelChangeCause::User
        | ModelChangeCause::RoutingDefault
        | ModelChangeCause::Feedback
        | ModelChangeCause::Unknown => line,
    }
}
