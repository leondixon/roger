use super::widgets::{column, fill, row, Field, View};
use super::{run, Section};
use roger_core::{FontWeight, IconKind, SettingsAction};
use roger_kit::{completions, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Element, LayoutStyle, Placement, Side};
use roger_protocol::{AgentStatusView, SettingsCommand, UpsertAgentReq};
use roger_state::features::settings::field;

fn model_suggestions(view: &View<'_>) -> Option<Element> {
    let typed = view.state.settings_field(field::AGENT_MODEL).to_lowercase();
    let models = view.state.features.settings.models.as_ref()?;
    let mut seen = std::collections::HashSet::new();
    let mut choices: Vec<(String, String)> = Vec::new();
    for model in models
        .claude_code
        .models
        .iter()
        .chain(models.antigravity.models.iter())
    {
        if seen.insert(model.id.as_str()) {
            let label = if model.name.is_empty() {
                model.id.clone()
            } else {
                model.name.clone()
            };
            choices.push((model.id.clone(), label));
        }
    }
    if choices.iter().any(|(id, _)| id.to_lowercase() == typed) {
        return None;
    }
    let items = choices
        .into_iter()
        .filter(|(id, name)| {
            id.to_lowercase().contains(&typed) || name.to_lowercase().contains(&typed)
        })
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
        let mut block = column(10.0)
            .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
            .child(
                column(2.0)
                    .child(view.title(entry.label))
                    .child(view.detail(entry.description)),
            );
        let command = SettingsCommand::ListAgents {};
        if view.state.agents.is_empty() {
            if let Some(error) = view.state.load_error(command.clone()) {
                block = block.child(view.error(error));
            } else if view.state.is_loading(command) {
                block = block.child(view.muted("Loading…"));
            }
        } else {
            block = block.child(
                column(10.0)
                    .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
                    .children(view.state.agents.iter().map(|agent| card(view, agent))),
            );
        }
        blocks.push(block);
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
        view.status_badge(Tone::Success, "Available")
    } else {
        view.status_badge(Tone::Neutral, "Not found · Check command")
    };
    let mut actions = vec![view.switch(
        &format!("agent-enable-{id}"),
        &format!("Enable {}", agent.name),
        agent.enabled,
        run(toggled(agent)),
    )];
    if !agent.builtin && !view.confirming(&key) {
        actions.push(view.danger_icon_button(
            &format!("agent-delete-{id}"),
            &format!("Delete agent {}", agent.name),
            IconKind::Trash2,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }
    let header = view.card_header_titled(
        IconKind::Bot,
        view.text_lh(
            &agent.name,
            13.5,
            FontWeight::SemiBold,
            1.45,
            tokens.text_strong,
        )
        .ellipsis(),
        vec![view.outline_pill_badge(id.clone(), true), availability],
        actions,
    );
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
        card = card.child(view.card_detail(&agent.description));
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
        row(6.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(view.outline_pill_badge(agent.transport.clone(), true))
            .child(fill(0.0).child(view.mono_primary(&line))),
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
        .child(view.card_header_desc(IconKind::Plus, entry.label, entry.description, Vec::new()));
    if let Some(error) = &draft.agent_error {
        card = card.child(view.form_error("agent", error));
    }
    card.children(model_suggestions(view))
        .child(
            column(8.0)
                .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                .child(input(field::AGENT_ID, "Agent ID", "e.g. codex-acp"))
                .child(input(field::AGENT_NAME, "Display name", "e.g. Codex ACP"))
                .child(view.form_row(
                    "Transport",
                    fill(0.0).child(
                        view.text_lh(
                            "ACP (JSON-RPC stdio)",
                            12.5,
                            FontWeight::Regular,
                            1.45,
                            view.tokens.text_primary,
                        )
                        .ellipsis(),
                    ),
                ))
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
                )),
        )
        .child(row(8.0).child(fill(0.0)).child(view.submit_button_icon(
            "agent-submit",
            "Add Agent",
            "Saving…",
            Some(IconKind::Plus),
            saving,
            SettingsAction::SubmitAgent,
        )))
}
