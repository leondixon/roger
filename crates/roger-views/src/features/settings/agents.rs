use super::widgets::{fill, row, Field, View};
use super::{run, Section};
use roger_core::{FontWeight, IconKind, SettingsAction};
use roger_kit::{completions, label, ButtonVariant, MenuItem, Tone};
use roger_layout::{Element, Placement, Side};
use roger_protocol::{AgentStatusView, SettingsCommand, UpsertAgentReq};
use roger_state::features::settings::field;

fn model_suggestions(view: &View<'_>) -> Option<Element> {
    let typed = view.state.settings_field(field::AGENT_MODEL).to_lowercase();
    let choices = view.state.routing_model_choices();
    if choices.iter().any(|(id, _)| id.to_lowercase() == typed) {
        return None;
    }
    let items = choices
        .into_iter()
        .filter(|(id, name)| {
            id.to_lowercase().contains(&typed) || name.to_lowercase().contains(&typed)
        })
        .take(8)
        .map(|(id, name)| {
            let pick = SettingsAction::PickAgentModel(id.clone());
            MenuItem::new(format!("agent-model-{id}"), name, pick.into())
        })
        .collect();
    let placement = Placement {
        side: Side::Bottom,
        ..Default::default()
    };
    completions(
        view.ctx.ui,
        "agent-model-menu",
        field::AGENT_MODEL,
        placement,
        items,
        view.tokens,
    )
}

pub(super) fn build(view: &View<'_>) -> Section {
    let actions = vec![view.button(
        "agents-refresh",
        "Refresh",
        ButtonVariant::Secondary,
        Some(IconKind::Refresh),
        run(SettingsCommand::ListAgents {}),
    )];
    let mut blocks = Vec::new();
    if view.show("agents-list") {
        let entry = super::search::entry("agents-list");
        blocks.push(view.title(entry.label));
        blocks.push(view.detail(entry.description));
        let command = SettingsCommand::ListAgents {};
        if view.state.agents.is_empty() {
            if let Some(error) = view.state.load_error(command.clone()) {
                blocks.push(view.error(error));
            } else if view.state.is_loading(command) {
                blocks.push(view.muted("Loading…"));
            }
        }
        blocks.extend(view.state.agents.iter().map(|agent| card(view, agent)));
    }
    if view.show("agents-add") {
        blocks.push(add_form(view));
    }
    Section { actions, blocks }
}

fn toggled(agent: &AgentStatusView) -> SettingsCommand {
    let agent = agent.clone();
    SettingsCommand::UpdateAgent {
        id: agent.id.clone(),
        body: UpsertAgentReq {
            id: agent.id,
            name: agent.name,
            command: agent.command,
            description: agent.description,
            transport: agent.transport,
            args: agent.args,
            env: agent.env,
            default_model: agent.default_model,
            enabled: !agent.enabled,
        },
    }
}

fn card(view: &View<'_>, agent: &AgentStatusView) -> Element {
    let tokens = view.tokens;
    let id = &agent.id;
    let key = format!("agent:{id}");
    let availability = if agent.available {
        view.badge("Available", Tone::Success)
    } else {
        view.badge("Not found · Check command", Tone::Neutral)
    };
    let mut header = row(7.0)
        .child(Element::icon(IconKind::Sparkle, tokens.text_secondary, 15.0))
        .child(label(
            &agent.name,
            13.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(view.badge(id.clone(), Tone::Muted))
        .child(availability)
        .child(fill(0.0))
        .child(view.switch(
            &format!("agent-enable-{id}"),
            &format!("Enable {}", agent.name),
            agent.enabled,
            run(toggled(agent)),
        ));
    if !agent.builtin && !view.confirming(&key) {
        header = header.child(view.icon_button(
            &format!("agent-delete-{id}"),
            &format!("Delete agent {}", agent.name),
            IconKind::X,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }
    let mut card = view.card(&format!("agent-{id}")).child(header);
    if view.confirming(&key) {
        card = card.child(view.confirm_bar(
            &format!("agent-confirm-{id}"),
            &format!(
                "Removes “{}” from agents.json. Threads can no longer use it.",
                agent.name
            ),
            "Delete agent",
            SettingsAction::DeleteAgent(id.clone()),
        ));
    }
    if !agent.description.is_empty() {
        card = card.child(view.detail(&agent.description));
    }
    let command = agent
        .resolved_command
        .as_deref()
        .unwrap_or(&agent.command);
    let mut line = command.to_string();
    for arg in &agent.args {
        line.push(' ');
        line.push_str(arg);
    }
    card.child(
        row(8.0)
            .child(view.badge(agent.transport.clone(), Tone::Neutral))
            .child(fill(0.0).child(view.mono(&line))),
    )
}

fn add_form(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let entry = super::search::entry("agents-add");
    let input = |id, name, placeholder| {
        view.form_row(
            name,
            view.field(Field::new(id, name, placeholder).submit(SettingsAction::SubmitAgent)),
        )
    };
    let saving = view.state.is_loading(SettingsCommand::CreateAgent {
        body: Default::default(),
    });
    let mut card = view
        .card("settings-agents-add")
        .child(view.card_header(IconKind::Plus, entry.label, Vec::new()))
        .child(view.detail(entry.description));
    if let Some(error) = &draft.agent_error {
        card = card.child(view.error(error));
    }
    card.children(model_suggestions(view))
        .child(input(field::AGENT_ID, "Agent ID", "e.g. codex-acp"))
        .child(input(field::AGENT_NAME, "Display name", "e.g. Codex ACP"))
        .child(view.form_row("Transport", view.detail("ACP (JSON-RPC stdio)")))
        .child(input(
            field::AGENT_COMMAND,
            "Command",
            "e.g. npx or /usr/local/bin/my-agent",
        ))
        .child(input(
            field::AGENT_ARGS,
            "Arguments",
            "Space-separated args (e.g. acp --stdio)",
        ))
        .child(input(
            field::AGENT_MODEL,
            "Default model",
            "Optional default model",
        ))
        .child(input(
            field::AGENT_DESCRIPTION,
            "Description",
            "Short description",
        ))
        .child(row(8.0).child(fill(0.0)).child(view.submit_button(
            "agent-submit",
            "Add Agent",
            "Saving…",
            saving,
            SettingsAction::SubmitAgent,
        )))
}
