use crate::features::status_chips::status_chip;
use crate::features::widgets::small_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DiffAction, DockAction, Edges, FontKind, FontWeight, GuideAction,
    IconKind, InspectorAction, InspectorTab, ResolvedTokens, Role, ScrollAxis, TextAlign,
    TextStyle, UiAction, UiCommand,
};
use roger_kit::{hstack, label, menu, scroll_area, scroll_axis, ButtonVariant, MenuItem, Tone};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{
    is_model_pinned, pending_model_change, ModelSwitchWhen, OrchArtifact, OrchTask, OrchTaskStatus,
    ReviewCommand, StatusRefTone, TaskCommand,
};
use roger_state::features::model_switch::{is_turn_running, ModelRow, MODEL_MENU, MODEL_PILL};
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::plan::deck_cards::TicketPrefixes;
use roger_state::logic::threads::artifacts::group_artifact_versions;
use roger_state::logic::threads::assignments::{
    assigned_issue_key, internal_ticket_id, is_auto_fix_task,
};
use roger_state::logic::threads::design_canvas::is_design_kind;
use roger_state::logic::integrations::provider_limits::with_standing_in_note;
use crate::features::routing_badge::{task_classification_badge, BadgeSize};
use roger_state::logic::threads::routing_feedback::task_routing_escalation_note;
use roger_state::logic::threads::shell_script::is_shell_script_artifact;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::logic::threads::threads_hud::{
    describe_task_loop_badge, is_compute_paused_task, LoopBadgeTone,
};
use roger_state::logic::threads::video::is_video_artifact;
use roger_state::AppState;

const SWITCHER: &str = "insp-switcher";
const SWITCHER_ANCHOR: &str = "inspector-thread-switcher";

pub(crate) fn xs_icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    icon_size: f32,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_tooltip(name)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, icon_size))
}

fn sep(tokens: &ResolvedTokens) -> Element {
    Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h(16.0).shrink(0.0))
        .with_background(tokens.border_subtle)
}

pub(crate) fn compact_badge(text: impl Into<String>, tone: Tone, tokens: &ResolvedTokens) -> Element {
    let text = text.into();
    let (bg, _, fg) = tone.colors(tokens);
    Element::row(Role::Badge)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(18.0)
                .px(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(4.0)
        .child(label(text, tokens.size_2xs, FontWeight::Medium, fg))
}

pub(crate) fn pill_chip(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    icon: Option<IconKind>,
    active: bool,
    bordered: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let text = text.into();
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let (bg, border, fg) = if active {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if hovered {
        (
            tokens.bg_surface_hover,
            if bordered {
                tokens.border_medium
            } else {
                Color::TRANSPARENT
            },
            tokens.text_primary,
        )
    } else {
        (
            Color::TRANSPARENT,
            if bordered {
                tokens.border_subtle
            } else {
                Color::TRANSPARENT
            },
            tokens.text_secondary,
        )
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(9.0)
                .gap(5.0)
                .max_w(210.0)
                .shrink(0.0)
                .align(Align::Center)
                .clip(),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0)
        .with_action(action)
        .with_selected(active)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some(kind) = icon {
        el = el.child(Element::icon(kind, fg, 11.0));
    }
    el.child(label(text, tokens.size_xs, FontWeight::Medium, fg).ellipsis())
}

pub fn build(ctx: &RenderCtx<'_>, task: Option<&OrchTask>) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Region)
        .with_test_id("inspector-header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .h(43.0)
                .shrink(0.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 88.0))
                .gap(10.0)
                .align(Align::Center),
        );
    if let Some(task) = task {
        row = row
            .child(identity(ctx, task))
            .child(sep(tokens))
            .children(crate::features::artifacts::rail_toggle(ctx, task))
            .child(tabs(ctx, task))
            .child(actions(ctx, task));
    } else if let Some(file) = &ctx.state.features.inspector.open_file {
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        row = row
            .child(
                label(
                    clip_title(name),
                    tokens.size_sm,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .with_letter_spacing_em(-0.01)
                .with_test_id("inspector-title")
                .with_tooltip(file.path.clone()),
            )
            .child(roger_kit::spacer())
            .child(close_button(ctx));
    } else {
        row = row
            .child(roger_kit::spacer())
            .child(close_button(ctx));
    }
    row.children(crate::features::shell::dev_capture_pill(ctx))
        .with_background(tokens.bg_sidebar)
}

fn close_button(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let id = "inspector-close";
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if hovered {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let border = if hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let esc = Element::text(
        "Esc",
        TextStyle {
            font: FontKind::Mono,
            size: tokens.size_2xs,
            weight: FontWeight::Regular,
            line_height: 1.0,
            color: tokens.text_muted,
            align: TextAlign::Left,
            wrap: false,
        },
    );
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Close (Esc)")
        .with_tooltip("Close (Esc)")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .padding(Edges::new(0.0, 8.0, 0.0, 9.0))
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .with_action(UiAction::CloseInspector)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(esc)
        .child(Element::icon(IconKind::X, fg, 14.0))
}

fn ticket_chip(ctx: &RenderCtx<'_>, text: String, assigned: bool) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: if assigned {
            FontKind::Sans
        } else {
            FontKind::Mono
        },
        size: tokens.size_xs,
        weight: if assigned {
            FontWeight::SemiBold
        } else {
            FontWeight::Medium
        },
        line_height: 1.3,
        color: if assigned {
            tokens.text_primary
        } else {
            tokens.text_muted
        },
        align: TextAlign::Left,
        wrap: false,
    };
    let tip = if assigned {
        format!("This thread is assigned {text}")
    } else {
        "Internal ticket".to_string()
    };
    let inner = if assigned {
        crate::features::status_chips::issue_linked_text(ctx, &text, style, false)
    } else {
        Element::text(text.clone(), style)
    };
    Element::row(Role::Badge)
        .with_test_id("inspector-ticket-key")
        .with_label(text)
        .with_tooltip(tip)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 1.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(inner)
}

fn identity(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let base_title = if task.title.is_empty() {
        "Thread"
    } else {
        &task.title
    };
    let prefix = if task.parent_task_id.is_some() {
        "↳ "
    } else {
        ""
    };
    let switchable = state.tasks.len() + state.history_tasks.len() > 1;
    let title = if !switchable && state.inspector_tab == InspectorTab::Run {
        match state.features.inspector.runs.get(&task.id) {
            Some(run) => format!("Run to test · {}", run.label),
            None => format!("Run to test · {base_title}"),
        }
    } else {
        format!("{prefix}{base_title}")
    };
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Center)
            .shrink(1.0)
            .min_w(0.0)
            .max_w(340.0)
            .clip(),
    );

    let mut name = if switchable {
        let hovered = ctx.is_hovered(SWITCHER_ANCHOR);
        let focused = ctx.is_focused(SWITCHER_ANCHOR);
        let border = if focused {
            tokens.focus_ring
        } else if hovered {
            tokens.border_subtle
        } else {
            Color::TRANSPARENT
        };
        let mut sizers = Element::column(Role::Region).with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .align(Align::Start)
                .clip(),
        );
        sizers = sizers.child(
            label(
                title.as_str(),
                tokens.size_sm,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .with_letter_spacing_em(-0.01)
            .ellipsis(),
        );
        for candidate in widest_option_candidates(state, &title) {
            let mut ghost = label(
                candidate,
                tokens.size_sm,
                FontWeight::SemiBold,
                Color::TRANSPARENT,
            )
            .with_letter_spacing_em(-0.01)
            .with_role(Role::Region)
            .with_label("");
            ghost.style.height = Dim::Px(0.0);
            ghost.style.overflow_clip = true;
            sizers = sizers.child(ghost);
        }
        Element::row(Role::Button)
            .with_test_id(SWITCHER_ANCHOR)
            .with_label("Switch thread")
            .with_value(title.as_str())
            .with_tooltip(base_title)
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .padding(Edges::new(0.0, 22.0, 0.0, 8.0))
                    .gap(0.0)
                    .align(Align::Center)
                    .shrink(1.0)
                    .min_w(0.0)
                    .clip(),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .with_action(UiAction::Ui(UiCommand::TogglePopover {
                id: SWITCHER.into(),
                anchor: roger_core::AnchorTo::Node(SWITCHER_ANCHOR.into()),
            }))
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .child(sizers)
            .child(
                Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0).with_style(
                    LayoutStyle::default().pos_absolute(AbsoluteInset::new(
                        Some(8.0),
                        Some(6.0),
                        None,
                        None,
                    )),
                ),
            )
    } else {
        label(
            title.as_str(),
            tokens.size_sm,
            FontWeight::SemiBold,
            tokens.text_strong,
        )
        .with_letter_spacing_em(-0.01)
        .with_test_id("inspector-title")
        .ellipsis()
    };
    name.style.flex_shrink = 1.0;
    name.style.min_width = Dim::Px(0.0);
    row = row.child(name);

    if is_auto_fix_task(task) {
        row = row.child(compact_badge("Auto-fix", Tone::Accent, tokens));
    }
    let prefixes: TicketPrefixes = state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    if let Some(key) = assigned_issue_key(task) {
        row = row.child(ticket_chip(ctx, key.to_string(), true));
    } else if let Some(key) = internal_ticket_id(task, &prefixes) {
        row = row.child(ticket_chip(ctx, key, false));
    }
    let auto_fix = is_auto_fix_task(task);
    for source in &task.source_task_ids {
        let source_ref = state.format_source_thread_ref(source);
        if auto_fix {
            let mut chip = status_chip(ctx, "inspector-source-chip", source, &source_ref);
            chip.style = chip.style.max_w(140.0).min_w(0.0).shrink(1.0).clip();
            row = row.child(
                hstack(5.0)
                    .with_style(
                        LayoutStyle::row()
                            .gap(5.0)
                            .align(Align::Center)
                            .shrink(1.0)
                            .min_w(0.0),
                    )
                    .child(label("Fixes", tokens.size_xs, FontWeight::Regular, tokens.text_muted))
                    .child(chip),
            );
        } else {
            let id = format!("inspector-source-chip-{source}");
            let mut btn = small_button(
                ctx,
                &id,
                format!("From {source_ref}"),
                ButtonVariant::Secondary,
                None,
                UiAction::OpenThreadCard(source.clone()),
            )
            .with_tooltip(format!("Open source thread {source_ref}"));
            btn.style = btn.style.max_w(140.0).min_w(0.0).shrink(1.0);
            row = row.child(btn);
        }
    }
    row
}

fn widest_option_candidates(state: &AppState, current_title: &str) -> Vec<String> {
    let mut scored: Vec<(u32, String)> = state
        .tasks
        .iter()
        .chain(state.history_tasks.iter())
        .map(|task| {
            let prefix = if task.parent_task_id.is_some() {
                "↳ "
            } else {
                ""
            };
            let text = format!("{prefix}{}", task.title);
            let weight = text
                .chars()
                .map(|c| match c {
                    'm' | 'M' | 'w' | 'W' | '↳' => 14,
                    'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '\'' | '!' | ' ' => 5,
                    c if c.is_uppercase() => 12,
                    _ => 9,
                })
                .sum();
            (weight, text)
        })
        .filter(|(_, text)| text != current_title)
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().take(3).map(|(_, text)| text).collect()
}

fn clip_title(title: &str) -> String {
    const MAX: usize = 34;
    match title.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_string(),
    }
}

fn menu_heading(id: &str, text: String) -> MenuItem {
    MenuItem::new(id, text, UiAction::NoOp).disabled(true)
}

fn model_item(task_id: &str, row: &ModelRow, unavailable: Option<&str>) -> MenuItem {
    let pick = DockAction::PickModel {
        task_id: task_id.to_string(),
        choice: Some(row.value.clone()),
    };
    let mut item = MenuItem::new(
        format!("model-pick-{}", row.value),
        row.label.clone(),
        pick.into(),
    )
    .checked(false);
    if let Some(provider) = &row.sends_to {
        item = item.tooltip(format!("Sends this thread's conversation to {provider}"));
    }
    if let Some(reason) = unavailable.or(row.blocked.as_deref()) {
        item = item.plain_hint(reason).disabled(true);
    } else if !row.presets.is_empty() {
        item = item.plain_hint(row.presets.join(", "));
    }
    item
}

fn pick_items(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<MenuItem> {
    let state = ctx.state;
    let picks = state.model_menu(task);
    let unavailable = picks
        .locked
        .or_else(|| state.is_switching_model(&task.id).then_some("Switching…"));
    let mut items = vec![menu_heading(
        "model-active-preset",
        format!("Active preset: {}", state.active_preset_label()),
    )];
    let mut current = MenuItem::new("model-current", picks.current.label.clone(), UiAction::NoOp)
        .checked(true);
    if !picks.current.presets.is_empty() {
        current = current.plain_hint(picks.current.presets.join(", "));
    }
    items.push(current);
    if let Some(slot) = picks.slot.filter(|_| !picks.slot_picks.is_empty()) {
        let heading = format!("{} slot in your presets", slot.as_str());
        items.push(menu_heading("model-slot-heading", heading).separator_before());
        items.extend(
            picks
                .slot_picks
                .iter()
                .map(|row| model_item(&task.id, row, unavailable)),
        );
    }
    if !picks.others.is_empty() {
        items.push(menu_heading("model-all-heading", "All models".to_string()).separator_before());
        items.extend(
            picks
                .others
                .iter()
                .map(|row| model_item(&task.id, row, unavailable)),
        );
    }
    if picks.pinned {
        let pick = DockAction::PickModel {
            task_id: task.id.clone(),
            choice: None,
        };
        let mut item = MenuItem::new("model-default", "Use routing default", pick.into())
            .icon(IconKind::RotateCcw)
            .separator_before();
        if let Some(reason) = unavailable {
            item = item.plain_hint(reason).disabled(true);
        }
        items.push(item);
    }
    let fix = DockAction::FlagModel(task.id.clone());
    items.push(
        MenuItem::new("model-fix", "Fix classification…", fix.into())
            .icon(IconKind::Flag)
            .separator_before(),
    );
    items
}

fn apply_items(ctx: &RenderCtx<'_>, task: &OrchTask, choice: Option<&str>) -> Vec<MenuItem> {
    let state = ctx.state;
    let picks = state.model_menu(task);
    let picked = choice.and_then(|choice| {
        picks
            .slot_picks
            .iter()
            .chain(&picks.others)
            .find(|row| row.value == choice)
    });
    let title = match (picked, choice) {
        (Some(row), _) => format!("Switch to {}", row.label),
        (None, Some(choice)) => {
            let model = choice.split_once("::").map_or(choice, |(_, model)| model);
            let models = state.features.settings.models.as_ref();
            format!("Switch to {}", format_task_model_label(model, models))
        }
        (None, None) => "Use routing default".to_string(),
    };
    let mut items = vec![menu_heading("model-step-title", title)];
    if let Some(provider) = picked.and_then(|row| row.sends_to.as_deref()) {
        let text = format!("Conversation is sent to {provider}");
        items.push(menu_heading("model-step-sends", text));
    }
    let blocked = picks
        .locked
        .or_else(|| picked.and_then(|row| row.blocked.as_deref()));
    let apply = |id: &str, text: &str, when: ModelSwitchWhen, continue_last: bool| {
        let action = DockAction::ApplyModel {
            when,
            continue_last,
        };
        let item = MenuItem::new(id, text, action.into());
        match blocked {
            Some(reason) => item.plain_hint(reason).disabled(true),
            None => item,
        }
    };
    let (first, second) = if is_turn_running(task.status) {
        (
            apply(
                "model-apply-next",
                "After this turn",
                ModelSwitchWhen::NextTurn,
                false,
            ),
            apply(
                "model-apply-now",
                "Stop and switch now",
                ModelSwitchWhen::Now,
                true,
            ),
        )
    } else {
        (
            apply(
                "model-apply-next",
                "Switch",
                ModelSwitchWhen::NextTurn,
                false,
            ),
            apply(
                "model-apply-continue",
                "Switch and continue",
                ModelSwitchWhen::NextTurn,
                true,
            ),
        )
    };
    items.push(first.separator_before());
    if task.machine_run.is_none() {
        items.push(second);
    }
    items.push(
        MenuItem::new("model-back", "Back", DockAction::ModelMenuBack.into())
            .icon(IconKind::ChevronLeft)
            .separator_before(),
    );
    items
}

pub fn model_menu(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    if !ctx.ui.popovers.is_open(MODEL_MENU) {
        return None;
    }
    let items = match ctx.state.model_draft(&task.id) {
        Some(draft) => apply_items(ctx, task, draft.choice.as_deref()),
        None => pick_items(ctx, task),
    };
    let placement = Placement {
        side: Side::Bottom,
        align: Align::Start,
        offset: 6.0,
    };
    menu(ctx.ui, MODEL_MENU, placement, items, ctx.tokens)
}

pub fn switcher_menu(ctx: &RenderCtx<'_>, current: &OrchTask) -> Option<Element> {
    let items = ctx
        .state
        .tasks
        .iter()
        .chain(ctx.state.history_tasks.iter())
        .map(|task| {
            let prefix = if task.parent_task_id.is_some() {
                "↳ "
            } else {
                ""
            };
            MenuItem::new(
                format!("insp-switch-{}", task.id),
                format!("{prefix}{}", clip_title(&task.title)),
                UiAction::OpenThreadCard(task.id.clone()),
            )
            .checked(task.id == current.id)
        })
        .collect();
    menu(ctx.ui, SWITCHER, Placement::default(), items, ctx.tokens)
}

fn artifact_icon(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> IconKind {
    if is_shell_script_artifact(artifact, ctx.state.artifact_text(&artifact.id))
        || artifact.kind == "script"
    {
        IconKind::Terminal
    } else if is_video_artifact(artifact) {
        IconKind::Film
    } else if artifact.kind == "image" {
        IconKind::Image
    } else if artifact.kind == "url" {
        IconKind::ExternalLink
    } else if is_design_kind(&artifact.kind) {
        IconKind::LayoutTemplate
    } else if artifact.kind == "mermaid" {
        IconKind::Network
    } else if artifact.kind == "spec" {
        IconKind::FileCode2
    } else if artifact.kind == "diff" {
        IconKind::GitCompare
    } else if artifact.kind == "review_guide" {
        IconKind::ListChecks
    } else if artifact.kind == "test_results" {
        IconKind::CheckCircle2
    } else {
        IconKind::FileText
    }
}

fn tabs(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let area = scroll_area(ctx.ui, "inspector-tabs", tokens);
    let style = LayoutStyle::row()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(4.0)
        .padding(Edges::xy(0.0, 5.0))
        .align(Align::Center)
        .clip();
    let mut list = scroll_axis(area, ScrollAxis::Horizontal)
        .with_role(Role::TabList)
        .with_label("Thread views and artifacts")
        .with_style(style)
        .arrow_navigation(true);
    if let Some(scroll) = list.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }

    let view = |tab: InspectorTab, test_id: &str, text: &str, icon: IconKind| {
        tab_button(
            ctx,
            test_id,
            text,
            icon,
            state.inspector_tab == tab && state.features.inspector.open_file.is_none(),
            UiAction::SelectInspectorTab(tab),
        )
    };

    list = list.child(view(
        InspectorTab::Activity,
        "inspector-tab-activity",
        "Activity",
        IconKind::Activity,
    ));

    if !state.features.artifacts.rail {
        let open = state.features.artifacts.open.as_deref();
        let artifacts = state.artifacts.iter().filter(|a| a.task_id == task.id);
        for group in group_artifact_versions(artifacts) {
            let selected = state.inspector_tab == InspectorTab::Artifacts
                && state.features.inspector.open_file.is_none()
                && group.versions.iter().any(|a| Some(a.id.as_str()) == open);
            let title = if group.latest.title.is_empty() {
                &group.latest.kind
            } else {
                &group.latest.title
            };
            list = list.child(tab_button(
                ctx,
                &format!("inspector-artifact-tab-{}", group.latest.id),
                &clip_title(title),
                artifact_icon(ctx, group.latest),
                selected,
                InspectorAction::ShowArtifact(group.latest.id.clone()).into(),
            ));
        }
    }

    if task.project_id.is_some() && !task.is_repoless() || task.worktree_path.is_some() {
        list = list
            .child(view(
                InspectorTab::Diff,
                "inspector-tab-diff",
                "Diff",
                IconKind::GitCompare,
            ))
            .child(view(
                InspectorTab::Impact,
                "inspector-tab-impact",
                "Impact",
                IconKind::Share,
            ))
            .child(view(
                InspectorTab::ReviewGuide,
                "inspector-tab-guide",
                "Review guide",
                IconKind::ListChecks,
            ));
    }
    if state.features.inspector.runs.contains_key(&task.id)
        || state.inspector_tab == InspectorTab::Run
    {
        list = list.child(view(
            InspectorTab::Run,
            "inspector-tab-run",
            "Run",
            IconKind::Terminal,
        ));
    }
    list
}

fn tab_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    icon: IconKind,
    selected: bool,
    action: UiAction,
) -> Element {
    pill_chip(ctx, test_id, text, Some(icon), selected, false, action).with_role(Role::Tab)
}

fn actions(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let mut middle = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(5.0)
            .shrink(1.0)
            .min_w(0.0)
            .align(Align::Center)
            .padding(Edges::default())
            .clip(),
    );

    let tab = state.features.inspector.open_file.is_none();
    let tab = tab.then_some(state.inspector_tab);
    if tab == Some(InspectorTab::Activity) {
        let (text, tone) = status_badge(task);
        let loading = [false, true].into_iter().any(|refresh| {
            state.is_loading(TaskCommand::ActivitySummary {
                task_id: task.id.clone(),
                refresh,
            })
        });
        middle = middle
            .child(compact_badge(text, tone, tokens).with_test_id("inspector-status"))
            .child(
                xs_icon_button(
                    ctx,
                    "inspector-refresh-activity",
                    "Refresh activity summary",
                    if loading {
                        IconKind::Loader2
                    } else {
                        IconKind::Refresh
                    },
                    12.0,
                    InspectorAction::RefreshActivity(task.id.clone()).into(),
                )
                .with_disabled(loading),
            );
    }

    if tab == Some(InspectorTab::Impact) {
        let loading = state.is_loading(ReviewCommand::Diff {
            task_id: task.id.clone(),
        });
        middle = middle
            .children(crate::features::diff::header_meta(ctx, task))
            .child(xs_icon_button(
                ctx,
                "inspector-refresh-impact",
                "Refresh change impact",
                if loading {
                    IconKind::Loader2
                } else {
                    IconKind::Refresh
                },
                12.0,
                DiffAction::Refresh(task.id.clone()).into(),
            ));
    }

    if tab == Some(InspectorTab::Diff) {
        let loading = state.is_loading(ReviewCommand::Diff {
            task_id: task.id.clone(),
        });
        middle = middle
            .children(crate::features::diff::header_meta(ctx, task))
            .child(xs_icon_button(
                ctx,
                "inspector-diff-refresh",
                "Refresh",
                if loading {
                    IconKind::Loader2
                } else {
                    IconKind::Refresh
                },
                12.0,
                DiffAction::Refresh(task.id.clone()).into(),
            ));
    }

    if tab == Some(InspectorTab::ReviewGuide) {
        let loading = state.is_loading(ReviewCommand::Guide {
            task_id: task.id.clone(),
        }) || state.is_loading(ReviewCommand::GenerateGuide {
            task_id: task.id.clone(),
        });
        middle = middle.child(xs_icon_button(
            ctx,
            "inspector-refresh-guide",
            "Refresh review guide",
            if loading {
                IconKind::Loader2
            } else {
                IconKind::Refresh
            },
            12.0,
            GuideAction::Load(task.id.clone()).into(),
        ));
    }

    if tab == Some(InspectorTab::Artifacts) {
        middle = middle.children(crate::features::artifacts::header_actions(ctx, task));
    } else if matches!(tab, Some(InspectorTab::Diff | InspectorTab::ReviewGuide)) {
        middle = middle.children(crate::features::artifacts::export_actions(ctx, task));
    }

    let models = state.features.settings.models.as_ref();
    if let Some((badge, route_badge, _parts)) =
        task_classification_badge(ctx, task, BadgeSize::Regular)
    {
        let mut tip = format!("{route_badge} — Click to change model");
        if let Some(esc) = task_routing_escalation_note(task) {
            tip = format!("{tip}\n{esc}");
        }
        let mut tip = with_standing_in_note(&tip, task.preferred_model.as_deref(), models);
        let changes = state.task_model_changes(&task.id);
        let pinned = is_model_pinned(changes);
        if pinned {
            tip = format!("{tip}\nPinned to the model you picked");
        }
        let next = pending_model_change(changes).map(|change| {
            format!(
                "next: {}",
                format_task_model_label(&change.to_model, models)
            )
        });
        if let Some(next) = &next {
            tip = format!("{tip}\n{next}");
        }
        let hovered = ctx.is_hovered(MODEL_PILL) || ctx.is_focused(MODEL_PILL);
        let trailing = if state.is_model_flagged(&task.id) {
            Element::icon(IconKind::Flag, tokens.warning, 10.0)
        } else {
            Element::icon(IconKind::ChevronDown, tokens.text_muted, 10.0)
        };
        middle = middle.child(
            Element::row(Role::Button)
                .with_test_id(MODEL_PILL)
                .with_label(route_badge)
                .with_tooltip(tip)
                .with_action(DockAction::ModelMenu(task.id.clone()).into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .h(22.0)
                        .px(7.0)
                        .gap(4.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(1.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(tokens.radius_sm)
                .child(badge)
                .children(pinned.then(|| {
                    Element::icon(IconKind::MapPin, tokens.accent_text, 10.0)
                        .with_test_id("inspector-model-pinned")
                        .with_role(Role::Badge)
                        .with_label("Model pinned")
                }))
                .children(next.map(|next| {
                    Element::icon(IconKind::Clock, tokens.text_muted, 10.0)
                        .with_test_id("inspector-model-next")
                        .with_role(Role::Badge)
                        .with_label(next)
                }))
                .child(trailing),
        );
    }

    if state.can_action_in_repo(task) {
        middle = middle.child(pill_chip(
            ctx,
            "inspector-action-in-repo-btn",
            "Action in repo…",
            Some(IconKind::FolderGit2),
            state.action_in_repo_menu_open,
            true,
            UiAction::ToggleActionInRepoMenu,
        ));
    }

    if let Some(loop_badge) = describe_task_loop_badge(task) {
        let tone = match loop_badge.tone {
            LoopBadgeTone::Success => Tone::Success,
            LoopBadgeTone::Warning => Tone::Warning,
            LoopBadgeTone::Danger => Tone::Danger,
            LoopBadgeTone::Accent => Tone::Accent,
            LoopBadgeTone::Neutral => Tone::Muted,
        };
        let (bg, _, fg) = tone.colors(tokens);
        middle = middle.child(
            Element::row(Role::Badge)
                .with_test_id("inspector-loop-badge")
                .with_label(loop_badge.label.clone())
                .with_tooltip(loop_badge.detail.clone())
                .with_style(
                    LayoutStyle::row()
                        .h(18.0)
                        .px(6.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(bg)
                .with_radius(4.0)
                .child(label(
                    loop_badge.label.clone(),
                    tokens.size_xs,
                    FontWeight::Medium,
                    fg,
                )),
        );
    }

    let ended = matches!(
        task.status,
        OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
    ) || task.merged_at.is_some();
    if !ended {
        let autonomous = state.is_autonomous(&task.id);
        middle = middle.child(
            crate::features::cards::head::with_turbo_click(ctx, roger_kit::mode_toggle(
                "inspector-autonomy",
                state.autonomy_tag(&task.id),
                autonomous,
                UiAction::ToggleCardAutonomy(task.id.clone()),
                ctx.is_hovered("inspector-autonomy"),
                tokens,
            )
            .with_checked(Some(autonomous)), &task.id),
        );
    }
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(5.0)
            .shrink(1.0)
            .min_w(0.0)
            .align(Align::Center)
            .padding(Edges::default()),
    );
    if !middle.children.is_empty() {
        row = row.child(middle).child(sep(tokens));
    }
    row.child(close_button(ctx))
}

fn status_badge(task: &OrchTask) -> (String, Tone) {
    if is_compute_paused_task(task) {
        return ("Paused · Compute".to_string(), Tone::Warning);
    }
    let status = describe_thread_status(task);
    let tone = match status.tone {
        StatusRefTone::Live => Tone::Accent,
        StatusRefTone::Warn => Tone::Warning,
        StatusRefTone::Done => Tone::Success,
        StatusRefTone::Fail => Tone::Danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => Tone::Muted,
    };
    (status.label.to_string(), tone)
}
