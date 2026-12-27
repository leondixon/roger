use super::{composer, icon_button, Composer, Stop};
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, AnchorTo, Border, Color, ComposerAction, CursorKind, Edges, FontWeight, IconKind,
    LayerKind, Role, ShellAction, UiAction, UiCommand,
};
use roger_kit::{
    button, label, menu, paragraph, popover, text_field, ButtonVariant, FieldProps, MenuItem,
};
use roger_layout::{
    AbsoluteInset, Align, Element, ElementKind, Justify, LayerSpec, LayoutStyle, Placement, Side,
};
use roger_protocol::{AutonomyMode, LoopMode, Project, WorkerNodeStatus, NO_REPO_PROJECT_ID};
use roger_state::features::composer::{
    LAUNCHER_DRAFT, LOOP_COMMAND_FIELD, LOOP_CRITERIA_FIELD, LOOP_POPOVER, LOOP_TIMEOUT_FIELD,
    LOOP_TOGGLE,
};
use roger_state::logic::threads::thread_context::first_echo_line;

const NODE_MENU: &str = "launcher-node-menu";
const NODE_CHIP: &str = "launcher-node";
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
            tokens.border_medium,
            tokens.text_primary,
        )
    } else {
        (
            tokens.bg_surface,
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
                .h(26.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(fill)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0);
    if let Some(icon) = chip.icon {
        element = element.child(Element::icon(icon, ink, 11.0));
    }
    if let Some(dot) = chip.dot {
        element = element.child(dot_of(dot));
    }
    element.child(label(chip.text, 11.0, FontWeight::Medium, ink))
}

fn dot_of(color: Color) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
        .with_background(color)
        .with_radius(999.0)
}

fn project<'a>(ctx: &RenderCtx<'a>, reference: &str) -> Option<&'a Project> {
    let mut projects = ctx.state.projects.iter();
    projects.find(|p| p.id == reference || p.name.eq_ignore_ascii_case(reference))
}

fn echo(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let live = ctx.state.is_roger_replying();
    let text = if live {
        ctx.state
            .roger_status()
            .unwrap_or("Roger is working…")
            .to_string()
    } else if let Some(echo) = &ctx.state.features.composer.echo {
        echo.clone()
    } else {
        let mut messages = ctx.state.features.chats.messages.iter().rev();
        let reply = messages.find(|message| message.role == "assistant")?;
        first_echo_line(&reply.content)?
    };
    let ink = if live {
        tokens.accent_color
    } else {
        tokens.text_muted
    };
    Some(
        Element::row(Role::Region)
            .with_test_id("launcher-echo")
            .with_label(text.clone())
            .with_style(
                LayoutStyle::row()
                    .gap(7.0)
                    .px(10.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .clip(),
            )
            .child(dot_of(ink))
            .child(label(
                text,
                11.5,
                FontWeight::Regular,
                tokens.text_secondary,
            )),
    )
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

fn chat_chip(ctx: &RenderCtx<'_>) -> Element {
    let open = ctx.state.chat_card_shown();
    let count = ctx.state.open_standalone_chats().len();
    let text = if count > 0 {
        format!("Chat {count}")
    } else {
        "Chat".to_string()
    };
    chip(
        ctx,
        Chip {
            id: "launcher-chat",
            text,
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
    )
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
    Element::row(Role::Button)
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
                .h(26.0)
                .w(20.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .child(Element::icon(
            IconKind::ChevronUp,
            ctx.tokens.text_secondary,
            10.0,
        ))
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

fn loop_chip(ctx: &RenderCtx<'_>) -> Element {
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
            icon: Some(IconKind::RotateCcw),
            dot: None,
            active: config.is_some(),
            action: ComposerAction::EditLoop.into(),
            tooltip: &tooltip,
        },
    )
}

fn repo_chip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = ctx.state.selected_project.as_deref();
    let found = chosen.and_then(|reference| project(ctx, reference));
    let text = match (chosen, found) {
        (Some(NO_REPO_PROJECT_ID), _) => "No repo".to_string(),
        (_, Some(found)) => found.name.clone(),
        _ => "Auto".to_string(),
    };
    let color = found.and_then(|p| Color::parse_css(&p.color).ok());
    chip(
        ctx,
        Chip {
            id: "repo-chip",
            text,
            icon: Some(IconKind::Folder),
            dot: color.or(found.map(|_| tokens.accent_color)),
            active: chosen.is_some() || ctx.state.repo_popover_open,
            action: UiAction::ToggleRepoPopover,
            tooltip: "Optional project hint for new threads",
        },
    )
}

fn menu_item(ctx: &RenderCtx<'_>, id: &str, name: &str, on: bool, action: UiAction) -> Element {
    let tokens = ctx.tokens;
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
                .h(28.0)
                .grow(1.0)
                .px(8.0)
                .gap(8.0)
                .align(Align::Center)
                .clip(),
        );
    if on {
        row = row.with_background(tokens.accent_soft);
    } else if ctx.is_hovered(id) || ctx.is_focused(id) {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

fn repo_menu(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = ctx.state.selected_project.as_deref();
    let text = |value: &str| label(value, 12.5, FontWeight::Regular, tokens.text_primary);
    let pick = |project: Option<String>| UiAction::SelectProject(project);
    let mut list = Element::column(Role::Menu)
        .with_test_id("repo-popover")
        .with_label("Target project hint")
        .with_style(LayoutStyle::column().w(300.0).p(4.0).gap(2.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .arrow_navigation(false)
        .with_layer(LayerSpec {
            kind: LayerKind::Popover,
            anchor: Some(Anchor::Node("repo-chip".to_string())),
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
        .child(
            menu_item(
                ctx,
                "repo-opt-auto",
                "Auto project",
                chosen.is_none(),
                pick(None),
            )
            .child(dot_of(tokens.text_muted))
            .child(text("Auto project")),
        )
        .child(
            menu_item(
                ctx,
                "repo-opt-no-repo",
                "No repo (Research)",
                chosen == Some(NO_REPO_PROJECT_ID),
                pick(Some(NO_REPO_PROJECT_ID.to_string())),
            )
            .child(dot_of(tokens.text_muted))
            .child(text("No repo (Research)")),
        );
    for repo in &ctx.state.projects {
        let on = chosen.and_then(|reference| project(ctx, reference)) == Some(repo);
        let color = Color::parse_css(&repo.color).unwrap_or(tokens.accent_color);
        let id = format!("repo-opt-{}", repo.id);
        let mut row = menu_item(ctx, &id, &repo.name, on, pick(Some(repo.id.clone())))
            .child(dot_of(color))
            .child(text(&repo.name).with_style(LayoutStyle::default().grow(1.0).min_w(0.0)));
        if !repo.ticket_prefix.is_empty() {
            row = row.child(
                label(
                    repo.ticket_prefix.clone(),
                    10.5,
                    FontWeight::Medium,
                    tokens.text_muted,
                )
                .with_tooltip(format!("Ticket prefix: {}", repo.ticket_prefix)),
            );
        }
        if !repo.default_use_worktree {
            row = row.child(
                label("in-place", 10.5, FontWeight::Medium, tokens.warning)
                    .with_tooltip("Worktrees disabled for this repo — edits run in place"),
            );
        }
        let edit = ShellAction::OpenProjectEditor(Some(repo.id.clone()));
        list = list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(2.0).align(Align::Center))
                .child(row)
                .child(icon_button(
                    ctx,
                    &format!("repo-edit-{}", repo.id),
                    &format!("Edit {} settings", repo.name),
                    IconKind::Settings,
                    26.0,
                    edit.into(),
                )),
        );
    }
    let add = ShellAction::OpenProjectEditor(None);
    list.child(
        menu_item(ctx, "repo-add-project", "Add project…", false, add.into())
            .child(Element::icon(IconKind::Plus, tokens.text_secondary, 12.0))
            .child(text("Add project…")),
    )
}

fn node_name<'a>(ctx: &RenderCtx<'a>) -> &'a str {
    match ctx.state.features.composer.node_id.as_deref() {
        None => "Auto",
        Some(LOCAL_NODE) => "This Mac",
        Some(id) => {
            let worker = ctx.state.workers.iter().find(|worker| worker.id == id);
            worker.map_or("Auto", |worker| worker.name.as_str())
        }
    }
}

fn node_chip(ctx: &RenderCtx<'_>) -> Element {
    chip(
        ctx,
        Chip {
            id: NODE_CHIP,
            text: node_name(ctx).to_string(),
            icon: Some(IconKind::Cpu),
            dot: None,
            active: ctx.state.features.composer.node_id.is_some(),
            action: UiAction::Ui(UiCommand::TogglePopover {
                id: NODE_MENU.to_string(),
                anchor: AnchorTo::Node(NODE_CHIP.to_string()),
            }),
            tooltip: "Choose where this new thread runs",
        },
    )
}

fn node_menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    let chosen = ctx.state.features.composer.node_id.as_deref();
    let item = |id: &str, name: String, node: Option<&str>| {
        let action = ComposerAction::SetNode(node.map(str::to_string));
        MenuItem::new(id, name, action.into()).checked(chosen == node)
    };
    let mut items = vec![
        item("launcher-node-auto", "Auto (overflow)".to_string(), None),
        item(
            "launcher-node-local",
            "This Mac".to_string(),
            Some(LOCAL_NODE),
        ),
    ];
    items.extend(ctx.state.workers.iter().map(|worker| {
        let status = match worker.status {
            WorkerNodeStatus::Online => "online",
            WorkerNodeStatus::Degraded => "degraded",
            WorkerNodeStatus::Draining => "draining",
            WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => "offline",
        };
        let id = format!("launcher-node-{}", worker.id);
        let slots = format!(
            "{}/{}",
            worker.telemetry.active_slots, worker.telemetry.max_slots
        );
        let name = format!("{} · {status}", worker.name);
        item(&id, name, Some(&worker.id)).hint(slots)
    }));
    let placement = Placement {
        side: Side::Top,
        align: Align::Center,
        offset: 8.0,
    };
    menu(ctx.ui, NODE_MENU, placement, items, ctx.tokens)
}

fn text_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    variant: ButtonVariant,
    action: UiAction,
) -> Element {
    let (hovered, focused) = (ctx.is_hovered(id), ctx.is_focused(id));
    button(
        id, name, variant, None, action, hovered, focused, ctx.tokens,
    )
}

fn mode_button(ctx: &RenderCtx<'_>, id: &str, name: &str, mode: LoopMode) -> Element {
    let on = ctx.state.features.composer.loop_draft.mode == mode;
    let tokens = ctx.tokens;
    let mut element = Element::row(Role::Tab)
        .with_test_id(id)
        .with_label(name)
        .with_selected(on)
        .with_action(ComposerAction::LoopMode(mode).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(label(name, 11.5, FontWeight::Medium, tokens.text_primary));
    if on {
        element = element.with_background(tokens.accent_soft);
    }
    element
}

fn loop_field(ctx: &RenderCtx<'_>, id: &str, placeholder: &str) -> Element {
    let tokens = ctx.tokens;
    let field = text_field(
        ctx.ui,
        id,
        FieldProps {
            value: Some(ctx.state.field_text(id)),
            placeholder,
            size: 12.0,
            on_submit: Some(ComposerAction::ApplyLoop.into()),
            spellcheck: true,
            ..FieldProps::default()
        },
        tokens,
    );
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().padding(Edges::xy(8.0, 6.0)))
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_sm)
        .child(field.with_label(placeholder))
}

fn loop_settings(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let draft = ctx.state.features.composer.loop_draft;
    let on = ctx.state.features.composer.loop_config.is_some();
    let heading = |text: &str| label(text, 11.0, FontWeight::Medium, tokens.text_muted);
    let mut header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center))
        .child(
            label("Loop runner", 13.0, FontWeight::Bold, tokens.text_primary)
                .with_style(LayoutStyle::default().grow(1.0)),
        );
    if on {
        header = header.child(text_button(
            ctx,
            "loop-turn-off",
            "Turn off",
            ButtonVariant::Ghost,
            ComposerAction::SetLoop(None).into(),
        ));
    }
    let modes = Element::row(Role::TabList)
        .with_label("Check mode")
        .with_style(LayoutStyle::row().gap(4.0))
        .child(mode_button(
            ctx,
            "loop-mode-shell",
            "Shell check",
            LoopMode::ShellCheck,
        ))
        .child(mode_button(
            ctx,
            "loop-mode-self",
            "Self-check",
            LoopMode::SelfCheck,
        ));
    let step = |id: &str, name: &str, icon: IconKind, by: i32| {
        icon_button(
            ctx,
            id,
            name,
            icon,
            24.0,
            ComposerAction::LoopStep(by).into(),
        )
    };
    let iterations = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(8.0).align(Align::Center))
        .child(heading("Max iterations").with_style(LayoutStyle::default().grow(1.0)))
        .child(step(
            "loop-fewer",
            "Decrease max iterations",
            IconKind::ChevronDown,
            -1,
        ))
        .child(
            label(
                draft.max_iterations.to_string(),
                12.5,
                FontWeight::Medium,
                tokens.text_primary,
            )
            .with_test_id("loop-max"),
        )
        .child(step(
            "loop-more",
            "Increase max iterations",
            IconKind::ChevronUp,
            1,
        ));
    let check = if draft.mode == LoopMode::ShellCheck {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(5.0))
            .child(heading("Verify command"))
            .child(loop_field(
                ctx,
                LOOP_COMMAND_FIELD,
                "e.g. bun test && bun run lint",
            ))
            .child(paragraph(
                "Enter a shell command that exits 0 when checks pass.",
                11.0,
                tokens.text_muted,
                1.4,
            ))
    } else {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(5.0))
            .child(heading("Check criteria (optional)"))
            .child(loop_field(
                ctx,
                LOOP_CRITERIA_FIELD,
                "e.g. All visual tests pass with zero warnings",
            ))
    };
    let ready = ctx.state.loop_draft_config().is_some();
    let close = UiAction::Ui(UiCommand::ClosePopover {
        id: LOOP_POPOVER.to_string(),
    });
    let apply = text_button(
        ctx,
        "loop-apply",
        if on { "Done" } else { "Apply" },
        ButtonVariant::Primary,
        ComposerAction::ApplyLoop.into(),
    )
    .with_disabled(!ready)
    .with_effects(if ready { 1.0 } else { 0.5 }, 0.0, 0.0);
    let footer = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(8.0).justify(Justify::End))
        .child(text_button(
            ctx,
            "loop-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            close,
        ))
        .child(apply);
    Element::column(Role::Dialog)
        .with_label("Loop runner settings")
        .with_style(LayoutStyle::column().w(320.0).p(12.0).gap(10.0))
        .child(header)
        .child(modes)
        .child(check)
        .child(iterations)
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(5.0))
                .child(heading("Timeout (s)"))
                .child(loop_field(ctx, LOOP_TIMEOUT_FIELD, "300")),
        )
        .child(footer)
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
    let mut options = Element::row(Role::Region)
        .with_test_id("launcher-options")
        .with_label("New thread options")
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(chat_chip(ctx))
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).h(16.0).shrink(0.0))
                .with_background(ctx.tokens.border_medium),
        )
        .child(autonomous_chip(ctx))
        .child(autonomy_more(ctx))
        .child(loop_chip(ctx))
        .child(repo_chip(ctx));
    if !ctx.state.workers.is_empty() {
        options = options.child(node_chip(ctx));
    }
    let mut stack = Element::column(Role::Region)
        .with_test_id("launcher")
        .with_label("Orchestrator launcher")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(14.0, left))
                .w(width)
                .gap(7.0)
                .shrink(0.0),
        );
    stack = stack.children(crate::features::shell::trust_banner(ctx));
    if let Some(echo) = echo(ctx) {
        stack = stack.child(echo);
    }
    if let Some(notice) = secret_notice(ctx) {
        stack = stack.child(notice);
    }
    stack = stack.child(composer(ctx, &props)).child(options);
    if ctx.state.repo_popover_open {
        stack = stack.child(repo_menu(ctx));
    }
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
    );
    stack = stack
        .children(loop_popover)
        .children(node_menu(ctx))
        .children(autonomy_menu(ctx));
    stack
}
