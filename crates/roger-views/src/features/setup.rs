use crate::features::settings::presets::{self, changed_badge, Tiers};
use crate::features::settings::widgets::{column, fill, row, View};
use crate::features::settings::Search;
use crate::features::shell::{dialog_modal, DialogSpec};
use crate::main_view::RenderCtx;
use roger_core::{
    CursorKind, Edges, FontWeight, IconKind, NativeAction, Role, SettingsSection, SetupAction,
    SetupStep, Shadow, UiAction,
};
use roger_kit::{divider, label, paragraph, scroll_area, wrapping_row, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    SettingsCommand, SetupEngine, SetupEngineState, SetupInstallAction, SetupStatus, SetupTool,
    TierChoices,
};
use roger_state::logic::integrations::engine_setup::{engine_catalog, ready_engines, TierId};

const MODAL: &str = "setup-backdrop";

fn tier_copy(tier: TierId) -> (&'static str, &'static str) {
    match tier {
        TierId::Dispatch => (
            "Dispatch",
            "Reads each request in the launcher and picks the right work type.",
        ),
        TierId::Easy => (
            "Easy",
            "Lookups, status checks, mechanical edits, docs, and ticket admin.",
        ),
        TierId::Medium => (
            "Medium",
            "Bounded features, contained bugs, tests, UI tweaks, and research.",
        ),
        TierId::Hard => (
            "Hard",
            "Specs, stateful bugs, multi-file refactors, UI/UX, and security.",
        ),
        TierId::Hardest => (
            "Hardest",
            "Repo rearchitecture, core engines, and deep root causes.",
        ),
        TierId::Build3d => (
            "3D Build",
            "3D meshes, UVs, materials, and script execution.",
        ),
        TierId::Design3d => (
            "3D Design",
            "3D rigs, biomechanics, topology budget, and export design.",
        ),
        TierId::Chat => ("Chat", "Default model for standalone chats."),
        TierId::ChatFast => ("Chat Fast", "Fast model option for quick chat replies."),
        TierId::Define => ("Define", "Explains selected terms and concepts in context."),
    }
}

fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_string(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

pub fn build_setup_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let state = ctx.state;
    let dismiss = (!state.setup_saving()).then_some(UiAction::CloseSetup);
    dialog_modal(
        ctx,
        DialogSpec {
            id: MODAL,
            open: state.setup_open,
            dismiss: dismiss.clone(),
            autofocus: None,
            top_anchored: false,
        },
        || card(ctx, dismiss),
    )
}

fn card(ctx: &RenderCtx<'_>, dismiss: Option<UiAction>) -> Element {
    let tokens = ctx.tokens;
    let view = View {
        ctx,
        state: ctx.state,
        tokens,
        search: Search::default(),
    };
    let status = ctx.state.features.setup.status.as_ref();
    let choices = status
        .filter(|status| status.ready && ctx.state.setup_step == SetupStep::Models)
        .and_then(|_| ctx.state.setup_choices());
    let (title, subtitle) = if choices.is_some() {
        (
            "Choose your models",
            "Roger picks one of these for each kind of work. You can change them in Settings.",
        )
    } else {
        (
            "Connect your AI engines",
            "Roger works with whatever you have on this Mac. Any one of these is enough.",
        )
    };

    let mut close = view.modal_close_button("setup-close", "Close setup", UiAction::CloseSetup);
    close.action = dismiss;
    let header = row(12.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(14.0, 12.0, 12.0, 18.0))
                .gap(12.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .child(
            fill(4.0)
                .with_style(
                    LayoutStyle::column()
                        .gap(4.0)
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .margin(Edges::new(4.0, 0.0, 0.0, 0.0)),
                )
                .child(
                    label(title, 15.0, FontWeight::SemiBold, tokens.text_strong)
                        .with_role(Role::Heading),
                )
                .child(paragraph(subtitle, 12.5, tokens.text_secondary, 1.4)),
        )
        .child(close);

    let mut body_inner = column(8.0).with_style(
        LayoutStyle::column()
            .w_full()
            .gap(8.0)
            .min_h(330.0)
            .shrink(0.0),
    );
    body_inner = body_inner.children(check_error(&view));
    body_inner = match (status, &choices) {
        (None, _) if ctx.state.connection.is_demo() => body_inner.child(view.status(
            "Setup isn't available in the demo.",
            tokens.text_muted,
        )),
        (None, _) => {
            let command = SettingsCommand::SetupStatus { refresh: true };
            if ctx.state.load_error(command).is_none() {
                body_inner.child(view.status("Checking this Mac…", tokens.text_muted))
            } else {
                body_inner
            }
        }
        (Some(status), Some(choices)) => body_inner.children(models(&view, status, choices)),
        (Some(status), None) => body_inner.children(engines(&view, status)),
    };
    let body = column(0.0)
        .with_style(LayoutStyle::column().w_full().p(18.0).shrink(0.0))
        .child(body_inner);

    let mut card_style = LayoutStyle::column()
        .w((ctx.viewport.width * 0.94).min(640.0))
        .min_h(0.0)
        .clip();
    card_style.max_height = Dim::Percent(100.0);
    Element::column(Role::Dialog)
        .with_test_id("setup-modal")
        .with_label(title)
        .with_style(card_style)
        .with_background(tokens.bg_elevated)
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tokens.shadow_modal,
        })
        .child(header)
        .child(divider(tokens))
        .child(
            scroll_area(ctx.ui, "setup-scroll", tokens)
                .with_label("Setup")
                .with_style(LayoutStyle::column().min_h(0.0).shrink(1.0).clip())
                .child(body),
        )
        .child(divider(tokens))
        .child(footer(&view, status, choices.is_some()))
}

fn check_error(view: &View<'_>) -> Option<Element> {
    let checks = [true, false].map(|refresh| SettingsCommand::SetupStatus { refresh });
    let error = checks
        .into_iter()
        .find_map(|command| view.state.load_error(command))?;
    let retry = view.button_xs(
        "setup-retry",
        "Retry",
        ButtonVariant::Secondary,
        None,
        SetupAction::Refresh,
    );
    Some(view.banner_simple(
        Tone::Danger,
        &format!("Couldn't check this Mac. {error}"),
        Some(retry),
    ))
}

fn engine_badge(engine: &SetupEngine) -> (Tone, &'static str) {
    if engine.installing {
        return (Tone::Neutral, "Installing…");
    }
    match engine.state {
        SetupEngineState::Ready => (Tone::Success, "Ready"),
        SetupEngineState::NotInstalled => (Tone::Neutral, "Not installed"),
        SetupEngineState::NeedsSignIn => (Tone::Warning, "Not signed in"),
        SetupEngineState::NeedsRuntime => (Tone::Warning, "Needs Node.js"),
        _ => (Tone::Warning, "Needs attention"),
    }
}

fn tool_badge(tool: &SetupTool) -> (Tone, String) {
    if tool.installing {
        return (Tone::Neutral, "Installing…".to_string());
    }
    if tool.ready {
        let label = match tool.version.as_deref().filter(|v| !v.is_empty()) {
            Some(version) => format!("Ready · {version}"),
            None => "Ready".to_string(),
        };
        return (Tone::Success, label);
    }
    if tool.installed {
        let label = if tool.can_sign_in {
            "Not signed in"
        } else {
            "Needs attention"
        };
        return (Tone::Warning, label.to_string());
    }
    let tone = if tool.group == roger_protocol::SetupGroup::Optional {
        Tone::Neutral
    } else {
        Tone::Warning
    };
    (tone, "Not installed".to_string())
}

struct ToolActions<'a> {
    tool: &'a str,
    name: &'a str,
    install: Option<&'a SetupInstallAction>,
    can_sign_in: bool,
    installing: bool,
    install_label: &'a str,
    variant: ButtonVariant,
}

impl ToolActions<'_> {
    fn build(&self, view: &View<'_>, prefix: &str) -> Vec<Element> {
        let mut actions = Vec::new();
        let (tool, name) = (self.tool, self.name);
        match self.install {
            Some(SetupInstallAction::Auto { label }) => {
                let id = format!("{prefix}-install");
                let command = SettingsCommand::InstallTool {
                    id: tool.to_string(),
                };
                let button = if self.installing || view.state.is_loading(command.clone()) {
                    view.disabled_button(&id, "Installing…", self.variant)
                } else {
                    view.button(
                        &id,
                        self.install_label,
                        self.variant,
                        None,
                        UiAction::Run(Box::new(command.into())),
                    )
                };
                actions.push(
                    button
                        .with_label(format!("{} {name}", self.install_label))
                        .with_tooltip(label.as_str()),
                );
            }
            Some(SetupInstallAction::Link { label, url }) => {
                actions.push(view.button(
                    &format!("{prefix}-link"),
                    label,
                    self.variant,
                    Some(IconKind::ExternalLink),
                    UiAction::Native(NativeAction::OpenExternal(url.clone())),
                ));
            }
            None => {}
        }
        if self.can_sign_in {
            let command = SettingsCommand::SignInTool {
                id: tool.to_string(),
            };
            actions.push(
                view.button(
                    &format!("{prefix}-sign-in"),
                    "Sign in",
                    self.variant,
                    Some(IconKind::LogIn),
                    UiAction::Run(Box::new(command.into())),
                )
                .with_label(format!("Sign in to {name}")),
            );
        }
        actions
    }
}

fn item(
    view: &View<'_>,
    id: &str,
    name: &str,
    (tone, badge): (Tone, &str),
    notes: Vec<Element>,
    actions: Vec<Element>,
) -> Element {
    let badge = view
        .status_badge(tone, badge)
        .with_test_id(format!("{id}-status"))
        .with_label(badge);
    let title = wrapping_row(8.0)
        .child(
            label(name, 13.0, FontWeight::SemiBold, view.tokens.text_primary).ellipsis(),
        )
        .child(badge);
    let mut row_el = row(16.0)
        .with_test_id(id)
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .py(12.0)
                .gap(12.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(fill(2.0).child(title).children(notes));
    if !actions.is_empty() {
        row_el = row_el.child(wrapping_row(6.0).children(actions));
    }
    row_el
}

fn engines(view: &View<'_>, status: &SetupStatus) -> Vec<Element> {
    let any_ready = !ready_engines(&status.engines).is_empty();
    let mut engine_rows = Vec::new();
    for engine in &status.engines {
        let id = format!("setup-engine-{}", engine.id);
        let mut notes = Vec::new();
        if !engine.detail.is_empty() {
            notes.push(view.detail(&engine.detail));
        }
        if let Some(error) = engine.last_error.as_deref().filter(|e| !e.is_empty()) {
            notes.push(view.error(error));
        }
        let ready = engine.state == SetupEngineState::Ready;
        let broken = matches!(
            engine.state,
            SetupEngineState::NeedsSignIn | SetupEngineState::Error
        );
        let actions = match &engine.action_tool_id {
            Some(tool) if !ready => ToolActions {
                tool,
                name: &engine.name,
                install: engine.install.as_ref(),
                can_sign_in: engine.can_sign_in,
                installing: engine.installing,
                install_label: if engine.state == SetupEngineState::NeedsRuntime {
                    "Install Node.js"
                } else {
                    "Install"
                },
                variant: if any_ready {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Primary
                },
            }
            .build(view, &id),
            _ if !engine.builtin && broken => vec![view.button(
                &format!("{id}-settings"),
                "Open settings",
                ButtonVariant::Secondary,
                Some(IconKind::Settings),
                UiAction::OpenSettings(SettingsSection::Agents),
            )],
            _ => Vec::new(),
        };
        engine_rows.push(item(
            view,
            &id,
            &engine.name,
            engine_badge(engine),
            notes,
            actions,
        ));
    }

    let mut blocks = vec![view.rows(engine_rows)];

    let git_ready = status.tools.iter().find(|t| t.id == "git");
    let git_ready = git_ready.is_none_or(|git| git.ready);
    let open = view.state.features.setup.show_other_tools.unwrap_or(!git_ready);
    let chevron = if open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle_color = if view.ctx.is_hovered("setup-other-tools") {
        view.tokens.text_primary
    } else {
        view.tokens.text_secondary
    };
    let toggle = Element::row(Role::Button)
        .with_test_id("setup-other-tools")
        .with_label("Other tools")
        .with_checked(Some(open))
        .with_action(SetupAction::ShowOtherTools(!open).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .py(4.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(Element::icon(chevron, toggle_color, 12.0))
        .child(label("Other tools", 12.0, FontWeight::Regular, toggle_color));
    blocks.push(row(0.0).child(toggle));
    if !open {
        return blocks;
    }
    let mut tool_rows = Vec::new();
    for tool in &status.tools {
        let id = format!("setup-tool-{}", tool.id);
        let mut notes = vec![view.detail(&tool.purpose)];
        if !tool.ready && !tool.detail.is_empty() {
            notes.push(view.muted(&tool.detail));
        }
        if let Some(error) = tool.last_error.as_deref().filter(|e| !e.is_empty()) {
            notes.push(view.error(error));
        }
        let actions = ToolActions {
            tool: &tool.id,
            name: &tool.name,
            install: tool.install.as_ref(),
            can_sign_in: tool.can_sign_in,
            installing: tool.installing,
            install_label: "Install",
            variant: if tool.group == roger_protocol::SetupGroup::Optional {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Primary
            },
        }
        .build(view, &id);
        let (tone, badge) = tool_badge(tool);
        tool_rows.push(item(view, &id, &tool.name, (tone, &badge), notes, actions));
    }
    blocks.push(view.rows(tool_rows));
    if !status.homebrew {
        blocks.push(view.muted(
            "Homebrew isn't installed, so optional tools link to their download pages instead of installing in one click.",
        ));
    }
    blocks
}

fn models(view: &View<'_>, status: &SetupStatus, choices: &TierChoices) -> Vec<Element> {
    let state = view.state;
    let Some(selections) = state.setup_selections() else {
        return Vec::new();
    };
    let names: Vec<&str> = ready_engines(&status.engines)
        .into_iter()
        .map(|engine| engine.name.as_str())
        .collect();
    let note_banner = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .gap(12.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .with_background(view.tokens.bg_surface_hover)
        .with_radius(view.tokens.radius_md)
        .child(fill(0.0).child(view.detail(&format!("Showing models from {}.", listed(&names)))))
        .child(view.button(
            "setup-add-engine",
            "Add an engine",
            ButtonVariant::Secondary,
            None,
            SetupAction::ShowEngines,
        ));
    let mut blocks = vec![note_banner];
    if state.features.setup.save_failed {
        blocks.push(view.banner_simple(
            Tone::Danger,
            "Couldn't save your choices. Try again.",
            None,
        ));
    }

    let line = |title: Element, description: &str, control: Element| {
        row(16.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .py(12.0)
                    .gap(12.0)
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .wrapping()
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(fill(2.0).child(title).child(view.detail(description)))
            .child(control)
    };
    let all = state.model_presets();
    let apply = |id| SetupAction::ApplyPreset(id).into();
    let mut model_rows = vec![line(
        label("Preset", 13.0, FontWeight::SemiBold, view.tokens.text_primary).ellipsis(),
        "Switch all model slots at once, or save your own.",
        presets::picker_w(view, "setup-preset", 288.0, choices, &all, &apply),
    )];

    let catalog = engine_catalog(&status.engines);
    let pick = |pick| SetupAction::Pick(pick).into();
    let tiers = Tiers {
        prefix: "setup",
        catalog: &catalog,
        choices,
        pick: &pick,
    };
    for tier in TierId::ALL {
        let (name, description) = tier_copy(tier);
        let mut title = wrapping_row(8.0)
            .child(label(name, 13.0, FontWeight::SemiBold, view.tokens.text_primary).ellipsis());
        if selections.get(tier).changed {
            title = title.child(changed_badge(view));
        }
        model_rows.push(
            line(title, description, tiers.picks(view, tier, name))
                .with_test_id(format!("setup-tier-{}", tier.as_str()))
                .with_label(name),
        );
    }
    blocks.push(view.rows(model_rows));
    let open_settings = if state.setup_saving() {
        view.disabled_button("setup-open-settings", "Open Settings", ButtonVariant::Ghost)
    } else {
        view.button_xs(
            "setup-open-settings",
            "Open Settings",
            ButtonVariant::Ghost,
            None,
            SetupAction::ShowFallbackSettings,
        )
    };
    blocks.push(
        row(8.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .wrapping()
                    .min_w(0.0),
            )
            .child(fill(0.0).child(view.muted(
                "Fallback models for when a provider hits its limit are in Settings.",
            )))
            .child(open_settings),
    );
    blocks
}

fn footer(view: &View<'_>, status: Option<&SetupStatus>, choosing: bool) -> Element {
    let state = view.state;
    let footer = row(8.0).with_style(
        LayoutStyle::row()
            .w_full()
            .px(18.0)
            .py(12.0)
            .gap(8.0)
            .align(Align::Center)
            .justify(Justify::SpaceBetween)
            .wrapping()
            .min_w(0.0)
            .shrink(0.0),
    );
    if choosing {
        let saving = state.setup_saving();
        let action_btn = |id: &str, text: &str, variant: ButtonVariant, action: SetupAction| {
            if saving {
                view.disabled_button(id, text, variant)
            } else {
                view.button(id, text, variant, None, action)
            }
        };
        let save = if state.features.setup.editing_models {
            "Save"
        } else {
            "Start using Roger"
        };
        let save_btn = if saving {
            view.disabled_button("setup-save", "Saving…", ButtonVariant::Primary)
        } else {
            view.button(
                "setup-save",
                save,
                ButtonVariant::Primary,
                None,
                SetupAction::Save,
            )
        };
        return footer
            .child(action_btn(
                "setup-back",
                "Back",
                ButtonVariant::Ghost,
                SetupAction::ShowEngines,
            ))
            .child(
                wrapping_row(8.0)
                    .child(action_btn(
                        "setup-recommended",
                        "Use recommended",
                        ButtonVariant::Secondary,
                        SetupAction::UseRecommended,
                    ))
                    .child(save_btn),
            );
    }
    let command = SettingsCommand::SetupStatus { refresh: true };
    let recheck = if state.connection.is_demo() || state.is_loading(command) {
        view.disabled_button("setup-recheck", "Re-check", ButtonVariant::Secondary)
    } else {
        view.button(
            "setup-recheck",
            "Re-check",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            SetupAction::Refresh,
        )
    };
    let choose = if status.is_some_and(|status| status.ready) {
        view.button(
            "setup-choose-models",
            "Choose models",
            ButtonVariant::Primary,
            None,
            SetupAction::ChooseModels,
        )
    } else {
        view.disabled_button("setup-choose-models", "Choose models", ButtonVariant::Primary)
    };
    footer
        .child(view.button(
            "setup-later",
            "Set up later",
            ButtonVariant::Ghost,
            None,
            UiAction::CloseSetup,
        ))
        .child(wrapping_row(8.0).child(recheck).child(choose))
}
