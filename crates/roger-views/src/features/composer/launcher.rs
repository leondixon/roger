use super::{composer, icon_button, Composer, Stop};
use crate::features::cards::head::{new_thread_node_items, node_label, node_status_color};
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, AnchorTo, Border, Color, ComposerAction, CursorKind, Edges, FontKind, FontWeight,
    IconKind, LayerKind, Role, SettingsAction, SettingsSection, Shadow, ShellAction, TextAlign,
    TextStyle, UiAction, UiCommand, Wave,
};
use roger_kit::{
    label, menu, paragraph, popover, scroll_area, spacer, text_field, wrapping_row, ButtonVariant,
    FieldProps, MenuItem,
};
use roger_layout::{
    AbsoluteInset, Align, Element, ElementKind, Justify, LayerSpec, LayoutStyle, Placement, Side,
};
use roger_protocol::{
    is_every_machine, AutonomyMode, GithubDiscoveryState, LoopMode, Project, ProjectCommand, SettingsCommand,
    WorkspaceRepo, EVERY_MACHINE, NO_REPO_PROJECT_ID,
};
use roger_state::features::composer::{
    LAUNCHER_DRAFT, LAUNCHER_REPO_FIELD, LOOP_COMMAND_FIELD, LOOP_CRITERIA_FIELD, LOOP_POPOVER,
    LOOP_TIMEOUT_FIELD, LOOP_TOGGLE,
};
use roger_state::features::settings::hub::{
    ACTION_AWAY_DISMISS, ACTION_AWAY_START_LOCAL, HUB_NODE,
};
use roger_state::features::shell::ProjectForm;
use roger_state::logic::integrations::engine_setup::saved_tier_choices;
use roger_state::logic::integrations::model_presets::find_matching_preset;
use crate::features::routing_badge::{task_classification_badge, BadgeSize};
use roger_state::logic::threads::thread_context::first_echo_line;
use roger_state::AppState;

const NODE_MENU: &str = "launcher-node-menu";
const NODE_CHIP: &str = "launcher-node";
const PRESET_MENU: &str = "launcher-preset-menu";
const PRESET_CHIP: &str = "launcher-preset";
const AUTONOMY_MENU: &str = "launcher-autonomy-menu";
const AUTONOMY_CHIP: &str = "launcher-autonomy";
const LOCAL_NODE: &str = "local";

struct Chip<'a> {
    id: &'a str,
    text: String,
    icon: Option<IconKind>,
    dot: Option<Color>,
    active: bool,
    action: UiAction,
    tooltip: &'a str,
}

fn chip(ctx: &RenderCtx<'_>, chip: Chip<'_>) -> Element {
    let tokens = ctx.tokens;
    let (fill, border, ink) = if chip.active {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if ctx.is_hovered(chip.id) {
        (
            tokens.bg_surface_hover,
            tokens.border_subtle,
            tokens.text_primary,
        )
    } else {
        (
            Color::TRANSPARENT,
            tokens.border_subtle,
            tokens.text_secondary,
        )
    };
    let mut element = Element::row(Role::Button)
        .with_test_id(chip.id)
        .with_label(chip.text.clone())
        .with_action(chip.action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(chip.tooltip)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, border))
        .with_radius(999.0);
    if fill.a > 0.0 {
        element = element.with_background(fill);
    }
    if let Some(icon) = chip.icon {
        element = element.child(Element::icon(icon, ink, 11.0));
    }
    if let Some(dot) = chip.dot {
        element = element.child(dot_of(dot));
    }
    element.child(label(chip.text, 11.0, FontWeight::Medium, ink).ellipsis())
}

fn dot_of(color: Color) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
        .with_background(color)
        .with_radius(999.0)
}

fn project<'a>(ctx: &RenderCtx<'a>, reference: &str) -> Option<&'a Project> {
    let mut projects = ctx.state.projects.iter();
    projects.find(|p| p.id == reference || p.name.eq_ignore_ascii_case(reference))
}

pub(crate) fn echo(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let live = ctx.state.is_roger_replying();
    let latest_route = ctx
        .state
        .tasks
        .iter()
        .filter(|task| task.routing_slot.is_some() || task.work_type.is_some())
        .max_by(|a, b| a.created_at.cmp(&b.created_at))
        .and_then(|task| task_classification_badge(ctx, task, BadgeSize::Compact));
    let (base_text, route_badge) = if live {
        (
            ctx.state
                .roger_status()
                .unwrap_or_else(|| "Roger is working…".to_string()),
            None,
        )
    } else if let Some(echo) = &ctx.state.features.composer.echo {
        if echo.contains("->") {
            (echo.clone(), None)
        } else {
            (echo.clone(), latest_route)
        }
    } else {
        let mut messages = ctx.state.features.chats.messages.iter().rev();
        let reply = messages.find(|message| message.role == "assistant")?;
        let line = first_echo_line(&reply.content)?;
        if line.contains("->") {
            (line, None)
        } else {
            (line, latest_route)
        }
    };
    let accessible_label = match &route_badge {
        Some((_, plain, _)) => format!("{base_text} · {plain}"),
        None => base_text.clone(),
    };
    let ink = if live {
        tokens.success
    } else {
        tokens.text_muted
    };
    let mut dot = dot_of(ink);
    if live {
        dot = ctx.pulsing(dot, Wave::breathing(1.6));
    }
    let mut row = Element::row(Role::Region)
        .with_test_id("launcher-echo")
        .with_label(accessible_label)
        .with_style(
            LayoutStyle::row()
                .min_h(18.0)
                .gap(7.0)
                .px(10.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .child(dot)
        .child(
            label(
                base_text,
                11.0,
                FontWeight::Regular,
                if live {
                    tokens.text_secondary
                } else {
                    tokens.text_muted
                },
            )
            .ellipsis(),
        );
    if let Some((badge, _, _)) = route_badge.filter(|_| !ctx.is_compact()) {
        row = row
            .child(
                label("·", 11.0, FontWeight::Regular, tokens.text_muted)
                    .with_style(LayoutStyle::default().shrink(0.0)),
            )
            .child(badge);
    }
    Some(row)
}

fn secret_notice(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    ctx.state.features.composer.secret_blocked.then(|| {
        let text = "That looks like an API key. Ask for the MCP server without it, and paste the \
                    key into the card instead.";
        Element::row(Role::Alert)
            .with_test_id("launcher-secret-notice")
            .with_label(text)
            .with_style(LayoutStyle::row().gap(8.0).p(10.0).align(Align::Center))
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.warning))
            .with_radius(tokens.radius_md)
            .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 13.0))
            .child(paragraph(text, 12.0, tokens.text_primary, 1.4))
    })
}

pub(crate) fn hub_away_notice(ctx: &RenderCtx<'_>) -> Option<Element> {
    let pending = ctx.state.features.composer.hub_away_prompt.as_ref()?;
    let tokens = ctx.tokens;
    let hub_name = ctx.state.effective_hub_name().unwrap_or("The hub");
    let text = match pending
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(reason) => format!("{reason} Start on this Mac instead?"),
        None => format!(
            "{hub_name} is away. Auto placement needs the hub, or you can start this thread on this Mac."
        ),
    };
    Some(
        Element::row(Role::Alert)
            .with_test_id("launcher-hub-away")
            .with_label(text.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .p(10.0)
                    .align(Align::Center)
                    .wrapping()
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.warning))
            .with_radius(tokens.radius_md)
            .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 13.0))
            .child(
                paragraph(text, 12.0, tokens.text_primary, 1.4)
                    .with_style(LayoutStyle::default().grow(1.0).min_w(160.0)),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                    .child(xs_button(
                        ctx,
                        "launcher-hub-away-start-local",
                        "Start on this Mac",
                        ButtonVariant::Primary,
                        UiAction::Custom(ACTION_AWAY_START_LOCAL.to_string()),
                    ))
                    .child(xs_button(
                        ctx,
                        "launcher-hub-away-dismiss",
                        "Cancel",
                        ButtonVariant::Ghost,
                        UiAction::Custom(ACTION_AWAY_DISMISS.to_string()),
                    )),
            ),
    )
}

fn chat_chip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let open = ctx.state.chat_card_shown();
    let count = ctx.state.open_standalone_chats().len();
    let mut element = chip(
        ctx,
        Chip {
            id: "launcher-chat",
            text: "Chat".to_string(),
            icon: Some(if ctx.state.has_streaming_standalone_chat() {
                IconKind::Refresh
            } else {
                IconKind::MessageSquare
            }),
            dot: None,
            active: open,
            action: ComposerAction::ToggleChat.into(),
            tooltip: if open {
                "Close standalone chat"
            } else {
                "Open standalone chat to ask questions"
            },
        },
    );
    if count > 0 {
        element = element
            .with_label(format!("Chat {count}"))
            .child(
                Element::row(Role::Badge)
                    .with_style(
                        LayoutStyle::row()
                            .min_w(15.0)
                            .h(15.0)
                            .px(4.0)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_background(if open {
                        tokens.accent_soft
                    } else {
                        tokens.bg_surface_active
                    })
                    .with_radius(999.0)
                    .child(label(
                        count.to_string(),
                        10.0,
                        FontWeight::SemiBold,
                        if open {
                            tokens.accent_text
                        } else {
                            tokens.text_secondary
                        },
                    )),
            );
    }
    element
}

fn autonomous_chip(ctx: &RenderCtx<'_>) -> Element {
    let mode = ctx.state.launcher_autonomy();
    let turbo = mode == AutonomyMode::Turbo;
    let text = if turbo { "Turbo" } else { "Autonomous" };
    let tooltip = match mode {
        AutonomyMode::Off => {
            "Enable Autonomous mode for this new thread. Shift-click for Turbo, which also splits \
             the work across your machines."
        }
        AutonomyMode::Full => {
            "Autonomous mode ON — new thread will auto-resolve plans and decisions with \
             recommended defaults. Shift-click for Turbo."
        }
        AutonomyMode::Turbo => {
            "Turbo ON — new thread is autonomous and splits its work into parallel sub-threads \
             across your machines. Click or Shift-click to turn off."
        }
    };
    let next = if turbo {
        AutonomyMode::Off
    } else {
        AutonomyMode::Turbo
    };
    let element = chip(
        ctx,
        Chip {
            id: "autonomous-toggle",
            text: text.to_string(),
            icon: Some(if turbo {
                IconKind::Layers
            } else {
                IconKind::Bolt
            }),
            dot: None,
            active: mode.is_autonomous(),
            action: UiAction::ToggleAutonomous,
            tooltip,
        },
    );
    let element = if turbo { turbo_look(ctx, element) } else { element };
    element
        .on_shift_click(ComposerAction::SetAutonomy(next).into())
        .with_role(Role::Switch)
        .with_checked(Some(mode.is_autonomous()))
}

fn turbo_look(ctx: &RenderCtx<'_>, mut chip: Element) -> Element {
    let warning = ctx.tokens.warning;
    for child in &mut chip.children {
        match &mut child.kind {
            ElementKind::Icon { color, .. } => *color = warning,
            ElementKind::Text { style, .. } => style.color = warning,
            _ => {}
        }
    }
    chip.with_background(warning.with_alpha(0.16))
        .with_border(Border::new(1.5, warning))
}

/// why: the way to every mode without a Shift-click, for the keyboard and screen readers.
fn autonomy_more(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let shown = ctx.state.launcher_autonomy() == AutonomyMode::Turbo
        || ctx.is_hovered("autonomous-toggle")
        || ctx.ui.is_focused("autonomous-toggle")
        || ctx.is_hovered(AUTONOMY_CHIP)
        || ctx.ui.is_focused(AUTONOMY_CHIP)
        || ctx.ui.popovers.is_open(AUTONOMY_MENU);
    let hovered = ctx.is_hovered(AUTONOMY_CHIP);
    let mut btn = Element::row(Role::Button)
        .with_test_id(AUTONOMY_CHIP)
        .with_label("Choose autonomy mode")
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: AUTONOMY_MENU.to_string(),
            anchor: AnchorTo::Node(AUTONOMY_CHIP.to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip("Choose Off, Autonomous or Turbo")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset {
                    left: None,
                    right: Some(-5.0),
                    top: Some(-5.0),
                    bottom: None,
                })
                .h(16.0)
                .w(16.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_effects(if shown { 1.0 } else { 0.0 }, 0.0, 0.0)
        .child(Element::icon(
            IconKind::ChevronUp,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            10.0,
        ));
    if shown {
        btn = btn
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_elevated
            })
            .with_border(Border::new(1.0, tokens.border_medium));
    }
    btn
}

pub(crate) fn autonomous_group(ctx: &RenderCtx<'_>) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(autonomous_chip(ctx))
        .child(autonomy_more(ctx))
}

fn autonomy_menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    let chosen = ctx.state.launcher_autonomy();
    let item = |id: &str, name: &str, mode: AutonomyMode| {
        let action = ComposerAction::SetAutonomy(mode);
        MenuItem::new(id, name, action.into()).checked(chosen == mode)
    };
    let items = vec![
        item("launcher-autonomy-off", "Ask me", AutonomyMode::Off),
        item("launcher-autonomy-full", "Autonomous", AutonomyMode::Full),
        item("launcher-autonomy-turbo", "Turbo", AutonomyMode::Turbo)
            .hint("Shift-click"),
    ];
    let placement = Placement {
        side: Side::Top,
        align: Align::Center,
        offset: 8.0,
    };
    menu(ctx.ui, AUTONOMY_MENU, placement, items, ctx.tokens)
}

pub(crate) fn loop_chip(ctx: &RenderCtx<'_>) -> Element {
    let config = ctx.state.features.composer.loop_config.as_ref();
    let (text, tooltip) = match config {
        Some(config) => {
            let mode = if config.mode == LoopMode::ShellCheck {
                "Shell check"
            } else {
                "Self-check"
            };
            (
                format!("Loop · {}×", config.max_iterations),
                format!("Loop runner ON ({mode}, up to {}×)", config.max_iterations),
            )
        }
        None => (
            "Loop".to_string(),
            "Configure Repeat-Until-Check loop runner".to_string(),
        ),
    };
    chip(
        ctx,
        Chip {
            id: LOOP_TOGGLE,
            text,
            icon: Some(IconKind::Repeat),
            dot: None,
            active: config.is_some(),
            action: ComposerAction::EditLoop.into(),
            tooltip: &tooltip,
        },
    )
}

pub(crate) fn repo_chip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = ctx.state.selected_project.as_deref();
    let found = chosen.and_then(|reference| project(ctx, reference));
    let text = match (chosen, found) {
        (Some(NO_REPO_PROJECT_ID), _) => "No repo".to_string(),
        (_, Some(found)) => found.name.clone(),
        _ => "Auto".to_string(),
    };
    let (icon, dot) = match (chosen, found) {
        (Some(NO_REPO_PROJECT_ID), _) => (Some(IconKind::Search), None),
        (_, Some(found)) => (
            None,
            Some(Color::parse_css(&found.color).unwrap_or(tokens.accent_color)),
        ),
        _ => (Some(IconKind::Folder), None),
    };
    chip(
        ctx,
        Chip {
            id: "repo-chip",
            text,
            icon,
            dot,
            active: false,
            action: UiAction::ToggleRepoPopover,
            tooltip: "Workspace for new threads",
        },
    )
}

fn menu_item(ctx: &RenderCtx<'_>, id: &str, name: &str, on: bool, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let active = on || ctx.is_hovered(id) || ctx.ui.is_focused(id);
    let mut row = Element::row(Role::MenuItem)
        .with_test_id(id)
        .with_label(name)
        .with_selected(on)
        .with_checked(Some(on))
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .min_h(26.0)
                .grow(1.0)
                .padding(Edges::xy(9.0, 6.0))
                .gap(8.0)
                .align(Align::Center)
                .clip(),
        );
    if active {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

fn section_heading(ctx: &RenderCtx<'_>, text: &str) -> Element {
    label(text, 10.0, FontWeight::SemiBold, ctx.tokens.text_muted)
        .with_style(LayoutStyle::default().padding(Edges::new(4.0, 6.0, 2.0, 6.0)))
}

fn repo_tag_badge(ctx: &RenderCtx<'_>, text: &str) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_sm)
        .child(label(text, 9.5, FontWeight::Medium, tokens.text_muted))
}

pub(crate) fn repo_menu(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = ctx.state.selected_project.as_deref();
    let search_raw = ctx.state.workspace_search();
    let search = search_raw.trim().to_ascii_lowercase();
    let pasted_github = ctx
        .state
        .workspace_search_github_target()
        .filter(|slug| !ctx.state.has_registered_github_repo(slug));

    let item_text = |value: &str, active: bool| {
        label(
            value,
            11.0,
            FontWeight::Regular,
            if active {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        )
    };
    let pick = |project: Option<String>| UiAction::SelectProject(project);
    let auto_on = chosen.is_none();
    let norepo_on = chosen == Some(NO_REPO_PROJECT_ID);

    let search_submit = pasted_github.as_ref().map(|slug| {
        UiAction::run(ProjectCommand::Create {
            body: AppState::build_create_github_workspace_req(slug),
        })
    });
    let search_focused = ctx.is_focused(ProjectForm::GITHUB_SEARCH_FIELD);
    let search_box = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(
            1.0,
            if search_focused {
                tokens.focus_ring
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Search, tokens.text_muted, 11.0))
        .child(
            text_field(
                ctx.ui,
                ProjectForm::GITHUB_SEARCH_FIELD,
                FieldProps {
                    value: Some(search_raw),
                    placeholder: "Search or paste GitHub URL…",
                    size: 11.0,
                    on_submit: search_submit,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label("Search workspaces or paste GitHub URL"),
        );

    let mut list = Element::column(Role::Menu)
        .with_test_id("repo-popover")
        .with_label("Workspaces")
        .with_style(LayoutStyle::column().w(288.0).p(6.0).gap(3.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
        .arrow_navigation(false)
        .with_layer(LayerSpec {
            kind: LayerKind::Popover,
            anchor: Some(Anchor::Node("launcher-pill".to_string())),
            placement: Placement {
                side: Side::Top,
                align: Align::Center,
                offset: 8.0,
            },
            dismiss: Some(UiAction::ToggleRepoPopover),
            takes_focus: true,
            autofocus: None,
            inert: false,
        })
        .child(search_box);

    if search.is_empty() {
        list = list
            .child(
                menu_item(ctx, "repo-opt-auto", "Auto workspace", auto_on, pick(None))
                    .child(dot_of(tokens.text_muted))
                    .child(item_text(
                        "Auto workspace",
                        auto_on || ctx.is_hovered("repo-opt-auto"),
                    )),
            )
            .child(
                menu_item(
                    ctx,
                    "repo-opt-no-repo",
                    "No repo (Research)",
                    norepo_on,
                    pick(Some(NO_REPO_PROJECT_ID.to_string())),
                )
                .child(dot_of(tokens.text_muted))
                .child(item_text(
                    "No repo (Research)",
                    norepo_on || ctx.is_hovered("repo-opt-no-repo"),
                )),
            );
    }

    let matching_workspaces: Vec<&Project> = ctx
        .state
        .projects
        .iter()
        .filter(|repo| {
            if search.is_empty() {
                return true;
            }
            repo.name.to_ascii_lowercase().contains(&search)
                || repo.ticket_prefix.to_ascii_lowercase().contains(&search)
                || repo.repos.iter().any(|r| {
                    r.github_repo
                        .as_deref()
                        .is_some_and(|gh| gh.to_ascii_lowercase().contains(&search))
                        || r.path.to_ascii_lowercase().contains(&search)
                })
        })
        .collect();

    if !matching_workspaces.is_empty() {
        list = list.child(section_heading(ctx, "Workspaces"));
        for repo in matching_workspaces {
            let on = chosen.and_then(|reference| project(ctx, reference)) == Some(repo);
            let color = Color::parse_css(&repo.color).unwrap_or(tokens.accent_color);
            let id = format!("repo-opt-{}", repo.id);
            let edit_id = format!("repo-edit-{}", repo.id);
            let edit_visible = ctx.is_hovered(&id)
                || ctx.ui.is_focused(&id)
                || ctx.is_hovered(&edit_id)
                || ctx.ui.is_focused(&edit_id);
            let row_active = on || edit_visible;
            let mut row = menu_item(ctx, &id, &repo.name, on, pick(Some(repo.id.clone())))
                .with_background(Color::TRANSPARENT)
                .child(dot_of(color))
                .child(
                    item_text(&repo.name, row_active)
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                        .ellipsis(),
                );
            if repo.repos.len() > 1 {
                row = row.child(
                    repo_tag_badge(ctx, &format!("{} repos", repo.repos.len()))
                        .with_test_id(format!("repo-count-{}", repo.id)),
                );
            }
            if !repo.ticket_prefix.is_empty() {
                row = row.child(
                    Element::row(Role::Badge)
                        .with_tooltip(format!("Ticket prefix: {}", repo.ticket_prefix))
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(5.0, 1.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(tokens.bg_surface)
                        .with_radius(tokens.radius_sm)
                        .child(
                            Element::text(
                                repo.ticket_prefix.clone(),
                                TextStyle {
                                    font: FontKind::Mono,
                                    size: 10.0,
                                    weight: FontWeight::Medium,
                                    line_height: 1.3,
                                    color: tokens.text_muted,
                                    align: TextAlign::Center,
                                    wrap: false,
                                },
                            )
                            .with_letter_spacing_em(0.02),
                        ),
                );
            }
            if !repo.default_use_worktree {
                row = row.child(
                    Element::row(Role::Badge)
                        .with_tooltip("Worktrees disabled for this workspace — edits run in place")
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(5.0, 1.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(tokens.bg_surface_active)
                        .with_radius(999.0)
                        .child(label("in-place", 10.0, FontWeight::Regular, tokens.text_muted)),
                );
            }
            let edit = ShellAction::OpenProjectEditor(Some(repo.id.clone()));
            let edit_btn = icon_button(
                ctx,
                &edit_id,
                &format!("Edit {} settings", repo.name),
                IconKind::Edit,
                22.0,
                edit.into(),
            )
            .with_effects(if edit_visible { 1.0 } else { 0.0 }, 0.0, 0.0);
            let mut wrap = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(0.0, 3.0, 0.0, 0.0))
                        .gap(2.0)
                        .align(Align::Center),
                )
                .with_radius(tokens.radius_sm)
                .child(row)
                .child(edit_btn);
            if row_active {
                wrap = wrap.with_background(tokens.bg_surface_hover);
            }
            list = list.child(wrap);
        }
    }

    if let Some(slug) = pasted_github {
        let add_id = "repo-add-github-url";
        let add_active = ctx.is_hovered(add_id) || ctx.ui.is_focused(add_id);
        let create_action = UiAction::run(ProjectCommand::Create {
            body: AppState::build_create_github_workspace_req(&slug),
        });
        list = list.child(
            menu_item(
                ctx,
                add_id,
                &format!("Add {slug}"),
                false,
                create_action,
            )
            .child(Element::icon(IconKind::Plus, tokens.accent_text, 11.0))
            .child(
                label(
                    format!("Add {slug}"),
                    11.0,
                    FontWeight::Medium,
                    if add_active {
                        tokens.text_strong
                    } else {
                        tokens.accent_text
                    },
                )
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                .ellipsis(),
            ),
        );
    }

    let gh_sep = Element::container(Role::Separator)
        .with_style(
            LayoutStyle::default()
                .w_full()
                .h(1.0)
                .margin(Edges::xy(4.0, 2.0))
                .shrink(0.0),
        )
        .with_background(tokens.border_subtle);
    list = list.child(gh_sep);

    let gh_loading = ctx.state.is_loading_github_repos();
    let gh_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(2.0, 4.0, 0.0, 6.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label("On GitHub", 10.0, FontWeight::SemiBold, tokens.text_muted))
        .child(spacer())
        .child(
            icon_button(
                ctx,
                "repo-github-refresh",
                "Refresh GitHub repositories",
                if gh_loading {
                    IconKind::Loader2
                } else {
                    IconKind::Refresh
                },
                20.0,
                UiAction::run(ProjectCommand::GithubRepos {
                    q: None,
                    refresh: true,
                }),
            )
            .with_disabled(gh_loading),
        );
    list = list.child(gh_header);

    match ctx.state.github_repos() {
        Some(resp) if resp.state == GithubDiscoveryState::Ready => {
            let matching: Vec<_> = resp
                .repos
                .iter()
                .filter(|entry| {
                    search.is_empty()
                        || entry.name_with_owner.to_ascii_lowercase().contains(&search)
                })
                .take(30)
                .collect();
            if matching.is_empty() {
                let empty_msg = if search.is_empty() {
                    "No GitHub repos found"
                } else {
                    "No matching GitHub repos"
                };
                list = list.child(
                    Element::row(Role::Region)
                        .with_test_id("repo-gh-empty")
                        .with_style(LayoutStyle::row().padding(Edges::xy(8.0, 6.0)))
                        .child(label(empty_msg, 11.0, FontWeight::Regular, tokens.text_muted)),
                );
            } else {
                let rows: Vec<Element> = matching
                    .into_iter()
                    .map(|entry| {
                        let id = format!("repo-gh-{}", entry.name_with_owner);
                        let selected = entry
                            .project_id
                            .as_deref()
                            .is_some_and(|pid| chosen == Some(pid));
                        let hovered = ctx.is_hovered(&id) || ctx.ui.is_focused(&id);
                        let action = match &entry.project_id {
                            Some(project_id) => UiAction::SelectProject(Some(project_id.clone())),
                            None => UiAction::run(ProjectCommand::Create {
                                body: AppState::build_create_github_workspace_req(
                                    &entry.name_with_owner,
                                ),
                            }),
                        };
                        let visibility = if entry.private { "Private" } else { "Public" };
                        menu_item(ctx, &id, &entry.name_with_owner, selected, action)
                            .child(
                                item_text(&entry.name_with_owner, selected || hovered)
                                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                                    .ellipsis(),
                            )
                            .child(repo_tag_badge(ctx, visibility))
                    })
                    .collect();
                let mut scroller = scroll_area(ctx.ui, "repo-github-list", tokens)
                    .with_role(Role::Menu)
                    .arrow_navigation(false)
                    .children(rows);
                scroller.style = scroller.style.w_full().max_h(176.0).gap(2.0).clip();
                list = list.child(scroller);
            }
        }
        Some(resp) if resp.state == GithubDiscoveryState::NotInstalled => {
            let installing = ctx.state.is_loading(SettingsCommand::InstallTool {
                id: "gh".to_string(),
            });
            list = list.child(
                Element::row(Role::Region)
                    .with_test_id("repo-gh-not-installed")
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(6.0, 5.0))
                            .gap(8.0)
                            .align(Align::Center),
                    )
                    .child(
                        paragraph(
                            "Install GitHub CLI to see your repos",
                            11.0,
                            tokens.text_secondary,
                            1.35,
                        )
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                    )
                    .child(
                        xs_button(
                            ctx,
                            "repo-gh-install",
                            if installing { "Installing…" } else { "Install" },
                            ButtonVariant::Secondary,
                            UiAction::run(SettingsCommand::InstallTool {
                                id: "gh".to_string(),
                            }),
                        )
                        .with_disabled(installing),
                    ),
            );
        }
        Some(resp) if resp.state == GithubDiscoveryState::SignedOut => {
            let signing_in = ctx.state.is_loading(SettingsCommand::SignInTool {
                id: "gh".to_string(),
            });
            list = list.child(
                Element::row(Role::Region)
                    .with_test_id("repo-gh-signed-out")
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(6.0, 5.0))
                            .gap(8.0)
                            .align(Align::Center),
                    )
                    .child(
                        paragraph(
                            "Sign in to see your repos",
                            11.0,
                            tokens.text_secondary,
                            1.35,
                        )
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                    )
                    .child(
                        xs_button(
                            ctx,
                            "repo-gh-sign-in",
                            if signing_in { "Signing in…" } else { "Sign in" },
                            ButtonVariant::Primary,
                            UiAction::run(SettingsCommand::SignInTool {
                                id: "gh".to_string(),
                            }),
                        )
                        .with_disabled(signing_in),
                    ),
            );
        }
        Some(resp) if resp.state == GithubDiscoveryState::Failed => {
            let err_text = resp
                .error
                .as_deref()
                .filter(|msg| !msg.trim().is_empty())
                .unwrap_or("Couldn't load GitHub repos");
            list = list.child(
                Element::row(Role::Region)
                    .with_test_id("repo-gh-failed")
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(6.0, 5.0))
                            .gap(8.0)
                            .align(Align::Center),
                    )
                    .child(
                        paragraph(err_text, 11.0, tokens.text_muted, 1.35)
                            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                    )
                    .child(xs_button(
                        ctx,
                        "repo-gh-retry",
                        "Retry",
                        ButtonVariant::Secondary,
                        UiAction::run(ProjectCommand::GithubRepos {
                            q: None,
                            refresh: true,
                        }),
                    )),
            );
        }
        _ => {
            let text = if gh_loading {
                "Loading GitHub repos…"
            } else {
                "No GitHub repos loaded"
            };
            list = list.child(
                Element::row(Role::Region)
                    .with_test_id("repo-gh-loading")
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(8.0, 6.0))
                            .gap(6.0)
                            .align(Align::Center),
                    )
                    .children(gh_loading.then(|| {
                        Element::icon(IconKind::Loader2, tokens.text_muted, 11.0)
                    }))
                    .child(label(text, 11.0, FontWeight::Regular, tokens.text_muted)),
            );
        }
    }

    let sep = Element::container(Role::Separator)
        .with_style(
            LayoutStyle::default()
                .w_full()
                .h(1.0)
                .margin(Edges::xy(4.0, 2.0))
                .shrink(0.0),
        )
        .with_background(tokens.border_subtle);
    let add = ShellAction::OpenProjectEditor(None);
    let add_active = ctx.is_hovered("repo-add-project") || ctx.ui.is_focused("repo-add-project");
    list.child(sep).child(
        menu_item(
            ctx,
            "repo-add-project",
            "Add a local folder…",
            false,
            add.into(),
        )
        .child(Element::icon(
            IconKind::FolderOpen,
            if add_active {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            11.0,
        ))
        .child(item_text("Add a local folder…", add_active)),
    )
}

fn node_name(ctx: &RenderCtx<'_>) -> String {
    let chosen = ctx.state.launcher_node_id();
    let known = chosen.is_none_or(|id| {
        matches!(id, LOCAL_NODE | HUB_NODE | EVERY_MACHINE)
            || ctx.state.workers.iter().any(|w| w.id == id)
            || ctx.state.features.settings.hub.workers.iter().any(|w| w.id == id)
    });
    node_label(ctx, chosen.filter(|_| known))
}

pub(crate) fn preset_chip(ctx: &RenderCtx<'_>) -> Element {
    let name = ctx.state.active_preset_label();
    chip(
        ctx,
        Chip {
            id: PRESET_CHIP,
            text: name.clone(),
            icon: Some(IconKind::Layers),
            dot: None,
            active: ctx.ui.popovers.is_open(PRESET_MENU),
            action: UiAction::Ui(UiCommand::TogglePopover {
                id: PRESET_MENU.to_string(),
                anchor: AnchorTo::Node(PRESET_CHIP.to_string()),
            }),
            tooltip: "Active routing preset — click to switch",
        },
    )
    .with_label(format!("Preset: {name}"))
}

fn preset_menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    let presets = ctx.state.model_presets();
    let chosen = ctx.state.settings.as_ref().and_then(|settings| {
        let choices = saved_tier_choices(settings);
        let selected = ctx.state.features.settings.draft.selected_preset.as_deref();
        find_matching_preset(&choices, &presets, selected).map(|p| p.id.clone())
    });
    let mut items: Vec<MenuItem> = presets
        .iter()
        .map(|preset| {
            MenuItem::new(
                format!("launcher-preset-{}", preset.id),
                preset.name.clone(),
                SettingsAction::ApplyPreset(preset.id.clone()).into(),
            )
            .checked(chosen.as_deref() == Some(preset.id.as_str()))
        })
        .collect();
    items.push(
        MenuItem::new(
            "launcher-preset-settings",
            "Configure slots in Settings…",
            UiAction::OpenSettings(SettingsSection::Providers),
        )
        .icon(IconKind::Settings)
        .separator_before(),
    );
    let placement = Placement {
        side: Side::Top,
        align: Align::Center,
        offset: 8.0,
    };
    menu(ctx.ui, PRESET_MENU, placement, items, ctx.tokens)
}

pub(crate) fn node_chip(ctx: &RenderCtx<'_>) -> Element {
    let dot = node_status_color(ctx, ctx.state.launcher_node_id());
    chip(
        ctx,
        Chip {
            id: NODE_CHIP,
            text: node_name(ctx),
            icon: if dot.is_some() {
                None
            } else {
                Some(IconKind::Server)
            },
            dot,
            active: false,
            action: UiAction::Ui(UiCommand::TogglePopover {
                id: NODE_MENU.to_string(),
                anchor: AnchorTo::Node(NODE_CHIP.to_string()),
            }),
            tooltip: "Choose where this new thread runs",
        },
    )
}

fn node_menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    let chosen = ctx.state.launcher_node_id();
    let mut items = new_thread_node_items(ctx, "launcher-node", chosen, |node| {
        ComposerAction::SetNode(node).into()
    });
    if ctx.state.can_choose_machine() {
        items.push(
            MenuItem::new(
                "launcher-node-every",
                "Every machine",
                ComposerAction::SetNode(Some(EVERY_MACHINE.to_string())).into(),
            )
            .checked(chosen.is_some_and(is_every_machine))
            .icon(IconKind::Layers)
            .tooltip("One thread per machine, with the results on one card")
            .separator_before(),
        );
    }
    let placement = Placement {
        side: Side::Top,
        align: Align::Center,
        offset: 8.0,
    };
    menu(ctx.ui, NODE_MENU, placement, items, ctx.tokens)
}

fn xs_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    variant: ButtonVariant,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let (bg, base_border, fg) = match variant {
        ButtonVariant::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        ),
        ButtonVariant::Secondary => (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        ButtonVariant::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            Color::TRANSPARENT,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
        ButtonVariant::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::TRANSPARENT,
            Color::WHITE,
        ),
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                base_border
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(label(name, 11.0, FontWeight::Medium, fg));
    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    el
}

fn mode_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    icon: IconKind,
    mode: LoopMode,
) -> Element {
    let on = ctx.state.features.composer.loop_draft.mode == mode;
    let hovered = ctx.is_hovered(id);
    let tokens = ctx.tokens;
    let ink = if on {
        tokens.accent_text
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let mut element = Element::row(Role::Tab)
        .with_test_id(id)
        .with_label(name)
        .with_selected(on)
        .with_action(ComposerAction::LoopMode(mode).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(4.0)
        .with_border(Border::new(
            1.0,
            if on {
                tokens.accent_border
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(icon, ink, 11.0))
        .child(label(name, 11.0, FontWeight::Medium, ink));
    if on {
        element = element.with_background(tokens.accent_soft);
    }
    element
}

fn loop_field(ctx: &RenderCtx<'_>, id: &str, placeholder: &str, mono: bool) -> Element {
    let tokens = ctx.tokens;
    let focused = ctx.is_focused(id);
    let field = text_field(
        ctx.ui,
        id,
        FieldProps {
            value: Some(ctx.state.field_text(id)),
            placeholder,
            font: if mono { FontKind::Mono } else { FontKind::Sans },
            size: 11.0,
            on_submit: Some(ComposerAction::ApplyLoop.into()),
            spellcheck: !mono,
            ..FieldProps::default()
        },
        tokens,
    );
    let mut wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(tokens.radius_sm)
        .child(field.with_label(placeholder));
    if focused {
        wrap = wrap.with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 2.0,
            color: tokens.accent_soft,
        });
    }
    wrap
}

fn loop_settings(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let draft = ctx.state.features.composer.loop_draft;
    let on = ctx.state.features.composer.loop_config.is_some();
    let heading = |text: &str| label(text, 10.0, FontWeight::Medium, tokens.text_secondary);
    let mut header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center))
        .child(Element::icon(IconKind::Repeat, tokens.text_strong, 12.0))
        .child(
            label("Loop runner", 11.0, FontWeight::SemiBold, tokens.text_strong)
                .with_style(LayoutStyle::default().grow(1.0)),
        );
    if on {
        header = header.child(xs_button(
            ctx,
            "loop-turn-off",
            "Turn off",
            ButtonVariant::Ghost,
            ComposerAction::SetLoop(None).into(),
        ));
    }
    let modes = Element::row(Role::TabList)
        .with_label("Check mode")
        .with_style(LayoutStyle::row().p(3.0).gap(4.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(mode_button(
            ctx,
            "loop-mode-shell",
            "Shell check",
            IconKind::Terminal,
            LoopMode::ShellCheck,
        ))
        .child(mode_button(
            ctx,
            "loop-mode-self",
            "Self-check",
            IconKind::Sparkle,
            LoopMode::SelfCheck,
        ));
    let step = |id: &str, name: &str, icon: IconKind, by: i32, disabled: bool| {
        let btn = icon_button(
            ctx,
            id,
            name,
            icon,
            22.0,
            ComposerAction::LoopStep(by).into(),
        )
        .with_radius(4.0)
        .with_disabled(disabled);
        if disabled {
            btn.with_cursor(CursorKind::Default).with_effects(0.4, 0.0, 0.0)
        } else {
            btn
        }
    };
    let stepper = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .p(2.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_sm)
        .child(step(
            "loop-fewer",
            "Decrease max iterations",
            IconKind::Minus,
            -1,
            draft.max_iterations <= 1,
        ))
        .child(
            Element::text(
                draft.max_iterations.to_string(),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Center,
                    wrap: false,
                },
            )
            .with_test_id("loop-max"),
        )
        .child(step(
            "loop-more",
            "Increase max iterations",
            IconKind::Plus,
            1,
            draft.max_iterations >= 25,
        ));
    let num_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(8.0).align(Align::End))
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
                .child(heading("Max iterations"))
                .child(stepper),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
                .child(heading("Timeout (s)"))
                .child(loop_field(ctx, LOOP_TIMEOUT_FIELD, "300", true)),
        );
    let check = if draft.mode == LoopMode::ShellCheck {
        let mut block = Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(4.0))
            .child(heading("Verify command"))
            .child(loop_field(
                ctx,
                LOOP_COMMAND_FIELD,
                "e.g. bun test && bun run lint",
                true,
            ));
        if ctx.state.field_text(LOOP_COMMAND_FIELD).trim().is_empty() {
            block = block.child(paragraph(
                "Enter a shell command that exits 0 when checks pass.",
                10.0,
                tokens.warning,
                1.35,
            ));
        }
        block
    } else {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(4.0))
            .child(heading("Check criteria (optional)"))
            .child(loop_field(
                ctx,
                LOOP_CRITERIA_FIELD,
                "e.g. All visual tests pass with zero warnings",
                false,
            ))
    };
    let ready = ctx.state.loop_draft_config().is_some();
    let close = UiAction::Ui(UiCommand::ClosePopover {
        id: LOOP_POPOVER.to_string(),
    });
    let apply = xs_button(
        ctx,
        "loop-apply",
        if on { "Done" } else { "Apply" },
        ButtonVariant::Primary,
        ComposerAction::ApplyLoop.into(),
    )
    .with_disabled(!ready)
    .with_effects(if ready { 1.0 } else { 0.5 }, 0.0, 0.0);
    let footer = Element::column(Role::Region)
        .with_style(LayoutStyle::column().gap(2.0))
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                .with_background(tokens.border_subtle),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(6.0).justify(Justify::End))
                .child(xs_button(
                    ctx,
                    "loop-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    close,
                ))
                .child(apply),
        );
    Element::column(Role::Dialog)
        .with_label("Loop runner settings")
        .with_style(LayoutStyle::column().w(296.0).p(10.0).gap(10.0))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .child(header)
        .child(modes)
        .child(check)
        .child(num_row)
        .child(footer)
}

const LAUNCHER_RESTING_WIDTH: f32 = 500.0;
const LAUNCHER_PILL_CHROME_W: f32 = 94.0;
const LAUNCHER_WIDTH_BUFFER: f32 = 12.0;

pub struct LauncherLayout {
    pub width: f32,
    pub left: f32,
    pub extra_height: f32,
}

pub fn launcher_layout(ctx: &RenderCtx<'_>) -> LauncherLayout {
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let max_w = crate::features::cards::active_card_max_width(ctx)
        .clamp(320.0, (stage_w - 40.0).max(320.0));
    let resting_w = LAUNCHER_RESTING_WIDTH.min(max_w);
    let text = ctx.state.composer_text.as_str();
    let text_style = TextStyle {
        font: FontKind::Sans.normal(),
        size: ctx.tokens.size_ui,
        weight: FontWeight::Regular,
        line_height: ctx.tokens.line_height,
        color: ctx.tokens.text_primary,
        align: TextAlign::Left,
        wrap: false,
    };
    let measurer = ctx.measurer();
    let max_line_w = text
        .split('\n')
        .map(|line| measurer.measure(line, &text_style, None).width)
        .fold(0.0_f32, f32::max);
    let desired_w = (max_line_w + LAUNCHER_PILL_CHROME_W + LAUNCHER_WIDTH_BUFFER).ceil();
    let width = desired_w.clamp(resting_w, max_w);
    let left = ((stage_w - width) * 0.5).max(20.0);

    let editor_w = (width - LAUNCHER_PILL_CHROME_W).max(1.0);
    let wrap_w = (editor_w - 2.0).max(1.0);
    let line_count = roger_layout::editor::wrap_lines(text, &text_style, Some(wrap_w), measurer)
        .len()
        .clamp(1, 8);
    let lh = roger_layout::editor::line_height(&text_style);
    let resting_row_h = (lh + 8.0).max(30.0);
    let current_row_h = (line_count as f32 * lh + 8.0).max(30.0);
    let extra_height = (current_row_h - resting_row_h).max(0.0);

    LauncherLayout {
        width,
        left,
        extra_height,
    }
}

fn short_repo_name(repo: &WorkspaceRepo) -> String {
    if let Some(gh) = repo
        .github_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return gh.rsplit('/').next().unwrap_or(gh).to_string();
    }
    if !repo.path.is_empty() {
        if let Some(name) = std::path::Path::new(&repo.path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|s| !s.is_empty())
        {
            return name.to_string();
        }
    }
    repo.repo_id.clone()
}

fn thread_repo_picker(ctx: &RenderCtx<'_>) -> Option<Element> {
    let project = ctx.state.selected_launcher_project()?;
    if project.repos.len() <= 1 {
        return None;
    }
    let tokens = ctx.tokens;
    let active_repo_id = ctx.state.selected_launcher_repo_id();

    let mut pills = wrapping_row(6.0)
        .with_test_id("launcher-repo-pills")
        .child(label(
            "Repo to change",
            11.0,
            FontWeight::Medium,
            tokens.text_muted,
        ));
    pills.style = pills.style.w_full().justify(Justify::Center).shrink(0.0);

    for repo in &project.repos {
        let id = format!("launcher-repo-pill-{}", repo.repo_id);
        let active = active_repo_id.as_deref() == Some(repo.repo_id.as_str());
        let name = short_repo_name(repo);
        let (fill, border, ink) = if active {
            (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
        } else if ctx.is_hovered(&id) {
            (
                tokens.bg_surface_hover,
                tokens.border_subtle,
                tokens.text_primary,
            )
        } else {
            (
                Color::TRANSPARENT,
                tokens.border_subtle,
                tokens.text_secondary,
            )
        };
        let mut pill = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name.clone())
            .with_checked(Some(active))
            .with_action(UiAction::InputChanged {
                id: LAUNCHER_REPO_FIELD.to_string(),
                text: repo.repo_id.clone(),
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(22.0)
                    .px(8.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, border))
            .with_radius(999.0)
            .child(label(name, 11.0, FontWeight::Medium, ink).ellipsis());
        if fill.a > 0.0 {
            pill = pill.with_background(fill);
        }
        pills = pills.child(pill);
    }

    let other_count = project.repos.len().saturating_sub(1);
    let note = format!(
        "The agent can read the other {other_count}. Changes there are not kept."
    );

    Some(
        Element::column(Role::Region)
            .with_test_id("launcher-repo-picker")
            .with_label("Repo to change")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .align(Align::Center)
                    .gap(4.0)
                    .padding(Edges::xy(10.0, 6.0))
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(pills)
            .child(
                label(note, 10.5, FontWeight::Regular, tokens.text_muted)
                    .with_test_id("launcher-repo-picker-note"),
            ),
    )
}

pub fn has_echo(ctx: &RenderCtx<'_>) -> bool {
    echo(ctx).is_some()
}

pub(crate) fn option_popovers(ctx: &RenderCtx<'_>) -> Vec<Element> {
    let autofocus_field = if ctx.state.features.composer.loop_draft.mode == LoopMode::ShellCheck {
        LOOP_COMMAND_FIELD
    } else {
        LOOP_CRITERIA_FIELD
    };
    let loop_popover = popover(
        ctx.ui,
        LOOP_POPOVER,
        Placement {
            side: Side::Top,
            align: Align::Center,
            offset: 8.0,
        },
        ctx.tokens,
        || loop_settings(ctx),
    )
    .map(|mut el| {
        if let Some(layer) = el.interact_mut().layer.as_mut() {
            layer.anchor = Some(Anchor::Node("launcher-pill".to_string()));
            layer.autofocus = Some(autofocus_field.to_string());
        }
        el
    });
    loop_popover
        .into_iter()
        .chain(preset_menu(ctx))
        .chain(node_menu(ctx))
        .chain(autonomy_menu(ctx))
        .collect()
}

pub fn launcher(ctx: &RenderCtx<'_>, left: f32, width: f32) -> Element {
    let replying = ctx.state.is_roger_replying();
    let props = Composer {
        field: "launcher-input",
        draft: LAUNCHER_DRAFT,
        value: &ctx.state.composer_text,
        placeholder: "Ask for something to be done…",
        lines: 1..=8,
        submit: UiAction::SubmitComposer,
        send_label: "Start background thread",
        stop: replying.then(|| Stop {
            label: "Stop dispatching",
            action: ComposerAction::StopReply.into(),
        }),
        catch_all: ctx.state.active_input == roger_core::TextInputTarget::Launcher,
    };
    let mut options = wrapping_row(6.0)
        .with_test_id("launcher-options")
        .with_label("New thread options")
        .child(chat_chip(ctx))
        .child(
            Element::container(Role::Separator)
                .with_style(
                    LayoutStyle::default()
                        .w(1.0)
                        .h(12.0)
                        .margin(Edges::xy(2.0, 0.0))
                        .shrink(0.0),
                )
                .with_background(ctx.tokens.border_subtle),
        )
        .child(autonomous_group(ctx))
        .child(loop_chip(ctx))
        .child(repo_chip(ctx))
        .child(preset_chip(ctx));
    if ctx.state.can_choose_machine() {
        options = options.child(node_chip(ctx));
    }
    options.style = options
        .style
        .w_full()
        .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
        .justify(Justify::Center);
    let mut stack = Element::column(Role::Region)
        .with_test_id("launcher")
        .with_label("Orchestrator launcher")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(10.0, left))
                .w(width)
                .gap(6.0)
                .shrink(0.0),
        );
    if let Some(echo) = echo(ctx) {
        stack = stack.child(echo);
    }
    if let Some(notice) = secret_notice(ctx) {
        stack = stack.child(notice);
    }
    if let Some(notice) = hub_away_notice(ctx) {
        stack = stack.child(notice);
    }
    stack = stack.child(composer(ctx, &props)).child(options);
    if let Some(picker) = thread_repo_picker(ctx) {
        stack = stack.child(picker);
    }
    if ctx.state.repo_popover_open {
        stack = stack.child(repo_menu(ctx));
    }
    stack = stack.children(option_popovers(ctx));
    stack
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_view_with;
    use roger_core::{AccentName, Size, ThemeMode, ViewMode};
    use roger_kit::Interaction;
    use roger_protocol::{AppSettings, NodeRoutingMode, WorkerNodeStatus, WorkerNodeView};
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn launcher_node_auto_label_matches_node_routing_mode() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.workers = vec![WorkerNodeView {
            id: "w1".to_string(),
            name: "Mac Mini".to_string(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            ..Default::default()
        }];

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let mut ui = Interaction::default();
        let initial = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        ui.command(
            UiCommand::TogglePopover {
                id: NODE_MENU.to_string(),
                anchor: AnchorTo::Node(NODE_CHIP.to_string()),
            },
            &initial,
        );

        for (mode, expected) in [
            (NodeRoutingMode::Balanced, "Auto (balanced)"),
            (NodeRoutingMode::PreferWorkers, "Auto (prefer workers)"),
            (NodeRoutingMode::LocalFirst, "Auto (overflow)"),
        ] {
            state.settings = Some(AppSettings {
                node_routing_mode: mode,
                ..Default::default()
            });
            let frame = render_view_with(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                &ui,
                0,
                &engine,
            );
            let auto_item = frame
                .ui_tree
                .find_by_test_id("launcher-node-auto")
                .expect("launcher-node-auto item");
            assert_eq!(auto_item.label, expected);
        }
    }

    #[test]
    fn launcher_multiline_keeps_short_card_anchored_until_collision() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(roger_core::CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(2));
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let ui = Interaction::default();
        let viewport = Size::new(1400.0, 880.0);

        let empty_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let empty_card = empty_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds;
        let empty_pill = empty_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;

        state.composer_text = "Line 1\nLine 2\nLine 3\nLine 4".to_string();
        let multi_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let multi_card = multi_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds;
        let multi_pill = multi_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;

        assert!(multi_pill.height > empty_pill.height + 40.0);
        assert!(
            (multi_card.y - empty_card.y).abs() < 0.5,
            "card shifted vertically from {} to {}",
            empty_card.y,
            multi_card.y
        );
        assert!(
            (multi_card.height - empty_card.height).abs() < 0.5,
            "card shrank unexpectedly from {} to {}",
            empty_card.height,
            multi_card.height
        );
        assert!(multi_card.bottom() <= multi_pill.y + 0.5);

        state.composer_text = "1\n2\n3\n4\n5\n6\n7\n8".to_string();
        let tight_viewport = Size::new(1400.0, 520.0);
        let tight_frame = render_view_with(
            &state,
            &tokens,
            tight_viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let tight_card = tight_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds;
        let tight_pill = tight_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;
        assert!(tight_card.y >= 44.0);
        assert!(tight_card.bottom() <= tight_pill.y + 0.5);

        state.apply_action(UiAction::SelectDeckIndex(0));
        let tall_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let tall_card = tall_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds;
        let tall_pill = tall_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;
        assert!(tall_card.bottom() <= tall_pill.y + 0.5);
    }

    #[test]
    fn launcher_expands_horizontally_up_to_active_card_max_width_before_wrapping() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(roger_core::CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(2));
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let ui = Interaction::default();
        let viewport = Size::new(1600.0, 900.0);

        let empty_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let card = empty_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds;
        let empty_pill = empty_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;
        assert!((empty_pill.width - LAUNCHER_RESTING_WIDTH).abs() < 0.5);
        assert!(empty_pill.width < card.width);

        state.composer_text =
            "Expand the launcher pill horizontally up to the active card max width before wrapping"
                .to_string();
        let mid_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let mid_pill = mid_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;
        assert!(mid_pill.width > empty_pill.width + 60.0);
        assert!(mid_pill.width <= card.width + 0.5);
        assert!(
            (mid_pill.height - empty_pill.height).abs() < 0.5,
            "pill wrapped before reaching card max width: {} vs {}",
            mid_pill.height,
            empty_pill.height
        );

        state.composer_text = "This is a much longer single-line prompt that exceeds the active card max width and should cap the launcher pill width to match the card before wrapping onto multiple lines cleanly".to_string();
        let long_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let long_pill = long_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap()
            .bounds;
        assert!(
            (long_pill.width - card.width).abs() < 0.5,
            "expected launcher width {} to match card width {}",
            long_pill.width,
            card.width
        );
        assert!(long_pill.height > empty_pill.height + 10.0);
    }

    #[test]
    fn workspace_selector_renders_workspaces_github_states_and_pasted_url() {
        use roger_protocol::{
            ApiCommand, ApiResponse, GithubRepoEntry, GithubReposResponse, ProjectReply,
            WorkspaceRepo,
        };
        use roger_state::BackendEffect;

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.projects = vec![Project {
            id: "ws-1".to_string(),
            name: "Platform".to_string(),
            color: "#1884fc".to_string(),
            repos: vec![
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r1".to_string(),
                    github_repo: Some("acme/web".to_string()),
                    is_main: true,
                    ..Default::default()
                },
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r2".to_string(),
                    github_repo: Some("acme/api".to_string()),
                    is_main: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];

        let effect = state.apply_action(UiAction::ToggleRepoPopover);
        assert!(matches!(
            effect,
            Some(BackendEffect::Api(cmd))
                if matches!(
                    *cmd,
                    ApiCommand::Project(ProjectCommand::GithubRepos {
                        q: None,
                        refresh: false
                    })
                )
        ));

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();

        state.apply_response(
            &ApiCommand::Project(ProjectCommand::GithubRepos {
                q: None,
                refresh: false,
            }),
            ApiResponse::Project(ProjectReply::GithubRepos(Box::new(GithubReposResponse {
                state: GithubDiscoveryState::Ready,
                account: Some("octocat".to_string()),
                error: None,
                repos: vec![
                    GithubRepoEntry {
                        name_with_owner: "acme/web".to_string(),
                        private: true,
                        project_id: Some("ws-1".to_string()),
                        ..Default::default()
                    },
                    GithubRepoEntry {
                        name_with_owner: "acme/docs".to_string(),
                        private: false,
                        project_id: None,
                        ..Default::default()
                    },
                ],
            }))),
        );

        let ready_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(ready_frame.ui_tree.find_by_test_id("repo-count-ws-1").is_some());
        assert!(ready_frame.ui_tree.find_by_test_id("repo-gh-acme/web").is_some());
        assert!(ready_frame.ui_tree.find_by_test_id("repo-gh-acme/docs").is_some());
        let footer = ready_frame
            .ui_tree
            .find_by_test_id("repo-add-project")
            .unwrap();
        assert_eq!(footer.label, "Add a local folder…");

        state.apply_response(
            &ApiCommand::Project(ProjectCommand::GithubRepos {
                q: None,
                refresh: false,
            }),
            ApiResponse::Project(ProjectReply::GithubRepos(Box::new(GithubReposResponse {
                state: GithubDiscoveryState::NotInstalled,
                ..Default::default()
            }))),
        );
        let not_installed = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(not_installed
            .ui_tree
            .find_by_test_id("repo-gh-install")
            .is_some());

        state.apply_response(
            &ApiCommand::Project(ProjectCommand::GithubRepos {
                q: None,
                refresh: false,
            }),
            ApiResponse::Project(ProjectReply::GithubRepos(Box::new(GithubReposResponse {
                state: GithubDiscoveryState::SignedOut,
                ..Default::default()
            }))),
        );
        state.apply_action(UiAction::InputChanged {
            id: ProjectForm::GITHUB_SEARCH_FIELD.to_string(),
            text: "https://github.com/acme/widget.git".to_string(),
        });
        let signed_out = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(signed_out
            .ui_tree
            .find_by_test_id("repo-gh-sign-in")
            .is_some());
        let add_pasted = signed_out
            .ui_tree
            .find_by_test_id("repo-add-github-url")
            .unwrap();
        assert_eq!(add_pasted.label, "Add acme/widget");
    }

    #[test]
    fn multi_repo_launcher_renders_repo_to_change_pills_and_note() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.projects = vec![Project {
            id: "ws-1".to_string(),
            name: "Platform".to_string(),
            color: "#1884fc".to_string(),
            repos: vec![
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r1".to_string(),
                    github_repo: Some("acme/web".to_string()),
                    is_main: true,
                    ..Default::default()
                },
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r2".to_string(),
                    github_repo: Some("acme/api".to_string()),
                    is_main: false,
                    ..Default::default()
                },
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r3".to_string(),
                    github_repo: Some("acme/design-system".to_string()),
                    is_main: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];
        state.apply_action(UiAction::SelectProject(Some("ws-1".to_string())));

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();

        let frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(frame.ui_tree.find_by_test_id("launcher-repo-picker").is_some());
        let web_pill = frame
            .ui_tree
            .find_by_test_id("launcher-repo-pill-r1")
            .expect("web pill");
        assert_eq!(web_pill.label, "web");
        assert_eq!(web_pill.checked, Some(true));
        let api_pill = frame
            .ui_tree
            .find_by_test_id("launcher-repo-pill-r2")
            .expect("api pill");
        assert_eq!(api_pill.label, "api");
        assert_eq!(api_pill.checked, Some(false));
        let ds_pill = frame
            .ui_tree
            .find_by_test_id("launcher-repo-pill-r3")
            .expect("design-system pill");
        assert_eq!(ds_pill.label, "design-system");
        assert_eq!(ds_pill.checked, Some(false));
        let note = frame
            .ui_tree
            .find_by_test_id("launcher-repo-picker-note")
            .expect("repo picker note");
        assert_eq!(
            note.label,
            "The agent can read the other 2. Changes there are not kept."
        );

        state.apply_action(UiAction::InputChanged {
            id: LAUNCHER_REPO_FIELD.to_string(),
            text: "r2".to_string(),
        });
        let updated = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert_eq!(
            updated
                .ui_tree
                .find_by_test_id("launcher-repo-pill-r1")
                .unwrap()
                .checked,
            Some(false)
        );
        assert_eq!(
            updated
                .ui_tree
                .find_by_test_id("launcher-repo-pill-r2")
                .unwrap()
                .checked,
            Some(true)
        );
    }
}
