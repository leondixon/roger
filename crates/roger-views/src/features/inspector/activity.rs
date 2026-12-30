use crate::features::status_chips::status_chip;
use crate::features::widgets::{banner, loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, Color, CursorKind, DocumentsAction, Edges, FontKind, FontWeight, IconKind,
    InspectorAction, MdEvent, ResolvedTokens, RichText, Role, Selectable, SetupStep, TextAlign,
    TextSpan, TextStyle, UiAction, Wave,
};
use roger_kit::{
    label, mono_line, rich::MarkdownView, split_wrapping_row, virtual_list, wrapping_row,
    ButtonVariant, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    AutofixLinkState, LoopMode, LoopPhase, LoopStopReason, MergeCheckState, ModelChange,
    OrchActivityStep, OrchActivitySummary, OrchAutofixLink, OrchTask, OrchTaskMessage,
    OrchTaskStatus, TaskCommand, ToolCallRecord,
};
use roger_state::logic::integrations::engine_setup::needs_setup;
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::threads::activity::{
    format_activity_model_label, format_raw_log_toggle_label, is_waiting_task_status,
};
use roger_state::logic::threads::model_switch::{is_visible_switch, model_at, switch_line};
use roger_state::logic::threads::restart_resume::is_resumed_after_restart;
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::threads_hud::{
    can_cancel_merge, describe_task_loop_badge, is_compute_paused_task,
    testing_before_merge,
};

const LIST: &str = "inspector-activity";
const COLUMN: f32 = 764.0;

pub fn failure_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let error = task.error.as_deref().filter(|error| !error.is_empty())?;
    if task.status != OrchTaskStatus::Failed {
        return None;
    }
    let mut actions = Vec::new();
    if needs_setup(error) {
        actions.push(small_button(
            ctx,
            "inspector-open-setup",
            "Open setup",
            ButtonVariant::Primary,
            None,
            UiAction::OpenSetup(SetupStep::default()),
        ));
    }
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .gap(8.0)
                    .padding(Edges::new(10.0, 20.0, 0.0, 20.0)),
            )
            .with_background(ctx.tokens.bg_chat)
            .child(banner(
                ctx,
                "inspector-failure",
                Tone::Danger,
                "Thread failed",
                &strip_status_refs(error),
                actions,
            ))
            .children(
                task.autofix_link
                    .as_ref()
                    .map(|link| autofix_link_row(ctx, "inspector-autofix-link", "inspector-autofix-chip", link)),
            ),
    )
}

fn autofix_link_row(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    chip_prefix: &str,
    link: &OrchAutofixLink,
) -> Element {
    let tokens = ctx.tokens;
    let (status_text, status_color, hint_text) = match link.state {
        AutofixLinkState::Active => (
            "Auto-fix running",
            tokens.accent_text,
            "Resumes when merged",
        ),
        AutofixLinkState::PendingReload => (
            "Fix merged",
            tokens.success,
            "Resumes once the fix is live",
        ),
    };
    let written = ctx.state.format_source_thread_ref(&link.task_id);
    let mut row = wrapping_row(6.0)
        .with_test_id(test_id)
        .with_label(format!("{status_text} · {hint_text}"))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(label(status_text, 12.0, FontWeight::SemiBold, status_color).ellipsis())
        .child(status_chip(ctx, chip_prefix, &link.task_id, &written))
        .child(label(hint_text, 11.5, FontWeight::Regular, tokens.text_muted).ellipsis());
    row.style = row.style.w_full().padding(Edges::xy(12.0, 8.0)).shrink(0.0);
    row
}

enum Row<'a> {
    Parent(&'a OrchTask),
    Autonomy,
    Loop,
    Merge,
    Breakdown,
    Goal,
    RawToggle,
    Live,
    DetailError(&'a str),
    DetailLoading,
    Message(&'a OrchTaskMessage),
    ModelChange(&'a ModelChange),
    NoSteps,
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let (header_rows, tail_messages) = rows(ctx, task);
    let header_len = header_rows.len();
    let switches = switch_positions(ctx, task, tail_messages);
    let count = header_len + tail_messages.len() + switches.len();
    let mut list = virtual_list(ctx.ui, LIST, count, 36.0, tokens, |index| {
        let item = if index < header_len {
            &header_rows[index]
        } else {
            let at = index - header_len;
            let before = switches.partition_point(|(position, _)| *position < at);
            &match switches.get(before) {
                Some((position, change)) if *position == at => Row::ModelChange(change),
                _ => Row::Message(&tail_messages[at - before]),
            }
        };
        let top = if index == 0 {
            24.0
        } else if is_raw_detail_row(item) {
            10.0
        } else {
            16.0
        };
        let bottom = if index + 1 == count { 40.0 } else { 0.0 };
        let row = row(ctx, task, item);
        Element::row(Role::ListItem)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .shrink(0.0)
                    .justify(Justify::Center)
                    .padding(Edges::new(top, 28.0, bottom, 28.0)),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(column_style())
                    .child(row),
            )
    });
    list.style.flex_grow = 1.0;
    let summary = state.features.inspector.summaries.get(&task.id);
    list.with_label("Activity")
        .with_value(summary.map_or_else(String::new, |s| s.headline.clone()))
}

fn switch_positions<'a>(
    ctx: &RenderCtx<'a>,
    task: &OrchTask,
    messages: &[OrchTaskMessage],
) -> Vec<(usize, &'a ModelChange)> {
    if !ctx.state.inspector_dialogue_expanded {
        return Vec::new();
    }
    ctx.state
        .task_model_changes(&task.id)
        .iter()
        .filter(|change| is_visible_switch(change))
        .enumerate()
        .map(|(earlier, change)| {
            let older = messages.partition_point(|m| m.created_at < change.created_at);
            (older + earlier, change)
        })
        .collect()
}

fn model_change_row(ctx: &RenderCtx<'_>, change: &ModelChange) -> Element {
    let tokens = ctx.tokens;
    let text = switch_line(change, ctx.state.features.settings.models.as_ref());
    Element::row(Role::Region)
        .with_test_id(format!("inspector-model-change-{}", change.id))
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .px(14.0)
                .align(Align::Center),
        )
        .child(Element::icon(IconKind::ArrowUpDown, tokens.text_muted, 11.0))
        .child(flexible(wrapped(text, tokens.size_2xs, tokens.text_muted)))
}

fn is_raw_detail_row(row: &Row<'_>) -> bool {
    matches!(
        row,
        Row::Live
            | Row::DetailError(_)
            | Row::DetailLoading
            | Row::Message(_)
            | Row::ModelChange(_)
            | Row::NoSteps
    )
}

fn xs_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    variant: ButtonVariant,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let text = text.into();
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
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
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(
            1.0,
            if focused { tokens.focus_ring } else { base_border },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_xs,
                weight: FontWeight::Medium,
                line_height: 14.0 / 11.0,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

fn headline(tokens: &ResolvedTokens, text: &str) -> Element {
    Element::text(
        strip_status_refs(text),
        TextStyle {
            font: FontKind::Sans,
            size: tokens.size_md,
            weight: FontWeight::SemiBold,
            line_height: 1.45,
            color: tokens.text_strong,
            align: TextAlign::Left,
            wrap: true,
        },
    )
    .with_letter_spacing_em(-0.01)
}

fn column_style() -> LayoutStyle {
    let mut style = LayoutStyle::column().grow(1.0).min_w(0.0);
    style.max_width = Dim::Px(COLUMN);
    style
}

fn loop_config_shown(task: &OrchTask) -> bool {
    task.loop_config
        .as_ref()
        .is_some_and(|config| config.mode != LoopMode::Off)
}

fn autonomy_banner_shown(task: &OrchTask, autonomous: bool) -> bool {
    autonomous
        && task.merged_at.is_none()
        && !matches!(
            task.status,
            OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
        )
}

fn rows<'a>(ctx: &RenderCtx<'a>, task: &'a OrchTask) -> (Vec<Row<'a>>, &'a [OrchTaskMessage]) {
    let state = ctx.state;
    let mut rows = Vec::with_capacity(12);
    let parent = task
        .parent_task_id
        .as_deref()
        .and_then(|id| state.task_by_id(id));
    if let Some(parent) = parent {
        rows.push(Row::Parent(parent));
    }
    if autonomy_banner_shown(task, state.is_autonomous(&task.id)) {
        rows.push(Row::Autonomy);
    }
    if loop_config_shown(task) {
        rows.push(Row::Loop);
    }
    if merge_notice(task).is_some() {
        rows.push(Row::Merge);
    }
    rows.push(Row::Breakdown);
    if !task.goal.is_empty() {
        rows.push(Row::Goal);
    }
    let tail = raw_log_rows(ctx, task, &mut rows);
    (rows, tail)
}

fn messages<'a>(ctx: &RenderCtx<'a>, task: &OrchTask) -> &'a [OrchTaskMessage] {
    ctx.state
        .task_messages
        .get(&task.id)
        .map_or(&[], Vec::as_slice)
}

fn raw_log_rows<'a>(
    ctx: &RenderCtx<'a>,
    task: &'a OrchTask,
    rows: &mut Vec<Row<'a>>,
) -> &'a [OrchTaskMessage] {
    let state = ctx.state;
    let command = TaskCommand::Detail {
        task_id: task.id.clone(),
    };
    let error = state.load_error(command.clone());
    let loading = state.is_loading(command);
    let messages = messages(ctx, task);
    let live = has_live_turn(ctx, task);
    let summary = state.features.inspector.summaries.get(&task.id);
    let has_tools = !live_tools(ctx, task).is_empty()
        || (messages.is_empty() && summary.is_some_and(|s| s.tool_call_count > 0));
    let has_summary_counts = summary.is_some_and(|s| s.tool_call_count > 0 || s.message_count > 0);
    if messages.is_empty()
        && !has_tools
        && !live
        && !has_summary_counts
        && error.is_none()
        && !loading
    {
        return &[];
    }
    rows.push(Row::RawToggle);
    if !state.inspector_dialogue_expanded {
        return &[];
    }
    if live {
        rows.push(Row::Live);
    }
    if let Some(error) = error {
        rows.push(Row::DetailError(error));
    }
    if !messages.is_empty() {
        return messages;
    } else if loading {
        rows.push(Row::DetailLoading);
    } else if error.is_none() && !live {
        rows.push(Row::NoSteps);
    }
    &[]
}

fn live_tools<'a>(ctx: &RenderCtx<'a>, task: &OrchTask) -> &'a [ToolCallRecord] {
    ctx.state
        .features
        .inspector
        .tool_calls
        .get(&task.id)
        .map_or(&[], Vec::as_slice)
}

fn has_live_turn(ctx: &RenderCtx<'_>, task: &OrchTask) -> bool {
    ctx.state.live_activity.contains_key(&task.id)
        || !live_tools(ctx, task).is_empty()
        || ctx.state.features.inspector.previews.contains_key(&task.id)
}

fn row(ctx: &RenderCtx<'_>, task: &OrchTask, row: &Row<'_>) -> Element {
    let tokens = ctx.tokens;
    match row {
        Row::Parent(parent) => parent_line(ctx, parent).children(ctx.state.runs_on(task).map(
            |machine| {
                text_line(
                    format!("· runs on {machine}"),
                    tokens.size_sm,
                    tokens.text_secondary,
                )
                .ellipsis()
            },
        )),
        Row::Autonomy => {
            let text = if ctx.state.is_turbo(&task.id) {
                "Turbo mode active — plans and decisions auto-resolve, and the work is split across your machines."
            } else {
                "Autonomous mode active — plans and decisions auto-resolve with recommended defaults."
            };
            Element::row(Role::Region)
                .with_test_id("inspector-autonomy-banner")
                .with_label(text)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .gap(12.0)
                        .padding(Edges::xy(12.0, 9.0))
                        .align(Align::Center),
                )
                .with_background(tokens.accent_soft)
                .with_border(Border::new(1.0, tokens.accent_border))
                .with_radius(tokens.radius_md)
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .grow(1.0)
                                .shrink(1.0)
                                .min_w(0.0)
                                .gap(7.0)
                                .align(Align::Center),
                        )
                        .child(Element::icon(IconKind::Bolt, tokens.accent_text, 12.0))
                        .child(flexible(wrapped(text, tokens.size_xs, tokens.accent_text))),
                )
                .child(xs_button(
                    ctx,
                    "inspector-autonomy-off",
                    "Turn off",
                    ButtonVariant::Secondary,
                    UiAction::ToggleCardAutonomy(task.id.clone()),
                ))
        }
        Row::Loop => loop_banner(ctx, task),
        Row::Merge => merge_banner(ctx, task),
        Row::Breakdown => breakdown_card(ctx, task),
        Row::Goal => Element::row(Role::Region)
            .with_test_id("inspector-goal")
            .with_label("Goal")
            .with_value(task.goal.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(10.0)
                    .padding(Edges::xy(14.0, 10.0))
                    .align(Align::Start),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .shrink(0.0)
                            .padding(Edges::new(2.0, 0.0, 0.0, 0.0)),
                    )
                    .child(
                        label("GOAL", tokens.size_2xs, FontWeight::SemiBold, tokens.text_muted)
                            .with_letter_spacing_em(0.04),
                    ),
            )
            .child(flexible(
                roger_kit::paragraph(
                    strip_status_refs(&task.goal),
                    tokens.size_xs,
                    tokens.text_secondary,
                    1.5,
                )
                .with_selectable(Selectable {
                    key: format!("inspector-goal:{}", task.id),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                }),
            )),
        Row::RawToggle => raw_toggle(ctx, task),
        Row::Live => live_card(ctx, task),
        Row::DetailError(error) => banner(
            ctx,
            "inspector-detail-error",
            Tone::Danger,
            "",
            error,
            vec![small_button(
                ctx,
                "inspector-detail-retry",
                "Retry",
                ButtonVariant::Secondary,
                None,
                InspectorAction::Reload(task.id.clone()).into(),
            )],
        ),
        Row::DetailLoading => loading(ctx, "inspector-detail-loading", "Loading raw tool log"),
        Row::Message(message) => message_row(ctx, task, message),
        Row::ModelChange(change) => model_change_row(ctx, change),
        Row::NoSteps => text_line(
            "No recorded steps for this thread yet.",
            tokens.size_xs,
            tokens.text_muted,
        ),
    }
}

fn parent_line(ctx: &RenderCtx<'_>, parent: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let id = "inspector-parent";
    let link_style = TextStyle {
        font: FontKind::Sans,
        size: tokens.size_xs,
        weight: FontWeight::Regular,
        line_height: 1.35,
        color: if ctx.is_hovered(id) {
            tokens.text_strong
        } else {
            tokens.text_primary
        },
        align: TextAlign::Left,
        wrap: false,
    };
    let mut span = TextSpan::new(parent.title.clone(), &link_style);
    span.underline = true;
    let link = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(parent.title.clone())
        .with_style(
            LayoutStyle::row()
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0)
                .align(Align::Center),
        )
        .with_action(UiAction::OpenThreadCard(parent.id.clone()))
        .with_focusable(true)
        .with_focused(ctx.is_focused(id))
        .with_cursor(CursorKind::Pointer)
        .child(Element::rich_text(RichText::new(&link_style, vec![span])).ellipsis());
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(4.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0),
        )
        .child(text_line("Sub-thread of", tokens.size_xs, tokens.text_muted))
        .child(link)
}

fn model_pill(summary: &OrchActivitySummary, tokens: &ResolvedTokens) -> Element {
    let ai = summary.source != "deterministic";
    let (bg, border, fg) = if ai {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else {
        (tokens.bg_surface, tokens.border_subtle, tokens.text_muted)
    };
    let tip = if summary.cached {
        "Cached summary (click Refresh to regenerate)"
    } else {
        "Freshly generated summary"
    };
    Element::row(Role::Badge)
        .with_label(format_activity_model_label(summary))
        .with_tooltip(tip)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 2.0))
                .gap(4.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0)
        .child(Element::icon(IconKind::Sparkle, fg, 10.0))
        .child(Element::text(
            format_activity_model_label(summary),
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.45,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

fn breakdown_card(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let summary = state.features.inspector.summaries.get(&task.id);
    let commands = [false, true].map(|refresh| TaskCommand::ActivitySummary {
        task_id: task.id.clone(),
        refresh,
    });
    let loading_now = commands.iter().any(|c| state.is_loading(c.clone()));
    let error = commands.iter().find_map(|c| state.load_error(c.clone()));

    let mut head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(
            Element::text(
                "WHAT IT’S BEEN UP TO",
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::SemiBold,
                    line_height: 1.45,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.05),
        );
    if let Some(summary) = summary {
        head = head.child(model_pill(summary, tokens));
        if loading_now {
            head = head
                .child(roger_kit::spacer())
                .child(text_line("Updating…", tokens.size_2xs, tokens.text_muted));
        }
    }
    let mut card = Element::column(Role::Region)
        .with_test_id("inspector-breakdown")
        .with_label("Activity breakdown")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_lg)
        .child(head);

    if let Some(summary) = summary {
        card = card.child(
            headline(tokens, &summary.headline)
                .with_role(Role::Heading)
                .with_test_id("inspector-headline"),
        );
        let focus = active_focus_text(state, task, summary);
        if let Some(focus) = focus {
            card = card.child(focus_strip(ctx, task, &focus));
        }
        if !summary.steps.is_empty() {
            let total = summary.steps.len();
            let timeline = Element::column(Role::List)
                .with_label("Activity milestones")
                .with_style(LayoutStyle::column().w_full().margin(Edges::new(2.0, 0.0, 0.0, 0.0)))
                .children(
                    summary
                        .steps
                        .iter()
                        .enumerate()
                        .map(|(index, step)| milestone(ctx, index, step, index + 1 == total)),
                );
            card = card.child(timeline);
        }
    } else if loading_now {
        card = card.child(text_line(
            "Summarizing thread dialogue with Helium…",
            tokens.size_xs,
            tokens.text_muted,
        ));
    } else if let Some(error) = error {
        card = card.child(banner(
            ctx,
            "inspector-summary-error",
            Tone::Danger,
            "",
            error,
            vec![small_button(
                ctx,
                "inspector-summary-retry",
                "Retry",
                ButtonVariant::Secondary,
                None,
                InspectorAction::RefreshActivity(task.id.clone()).into(),
            )],
        ));
    }
    card
}

fn active_focus_text(
    state: &roger_state::AppState,
    task: &OrchTask,
    summary: &OrchActivitySummary,
) -> Option<String> {
    let non_empty = |s: Option<&str>| s.filter(|t| !t.trim().is_empty()).map(str::to_string);
    if task.status.is_active() {
        return non_empty(summary.current_focus.as_deref())
            .or_else(|| non_empty(state.live_activity.get(&task.id).map(String::as_str)))
            .or_else(|| non_empty(task.current_activity.as_deref()));
    }
    if is_waiting_task_status(task.status) {
        return Some(
            non_empty(summary.current_focus.as_deref())
                .unwrap_or_else(|| "Waiting for your input".to_string()),
        );
    }
    None
}

fn focus_strip(ctx: &RenderCtx<'_>, task: &OrchTask, focus: &str) -> Element {
    let tokens = ctx.tokens;
    let waiting = is_waiting_task_status(task.status);
    let (name, tone) = if task.status == OrchTaskStatus::Paused {
        ("PAUSED", Tone::Warning)
    } else if waiting {
        ("WAITING", Tone::Warning)
    } else {
        ("RIGHT NOW", Tone::Accent)
    };
    let (background, border, foreground) = tone.colors(tokens);
    let focus = strip_status_refs(focus);
    let live = !(task.status == OrchTaskStatus::Paused || waiting);
    let (icon, icon_color, icon_size) = if live {
        (
            IconKind::Loader2,
            tokens.text_primary.with_alpha(0.75),
            13.0,
        )
    } else {
        (IconKind::Clock, tokens.text_primary, 11.0)
    };
    Element::row(Role::Region)
        .with_test_id("inspector-focus")
        .with_label(name)
        .with_value(focus.to_string())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(12.0, 9.0))
                .align(Align::Center),
        )
        .with_background(background)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(Element::icon(icon, icon_color, icon_size))
        .child(
            label(name, tokens.size_2xs, FontWeight::SemiBold, foreground)
                .with_letter_spacing_em(0.03),
        )
        .child(flexible(roger_kit::paragraph(
            focus,
            tokens.size_xs,
            tokens.text_primary,
            1.4,
        )))
}

pub fn flexible(mut element: Element) -> Element {
    element.style.flex_grow = 1.0;
    element.style.flex_shrink = 1.0;
    element.style.min_width = Dim::Px(0.0);
    element
}

fn milestone(ctx: &RenderCtx<'_>, index: usize, step: &OrchActivityStep, last: bool) -> Element {
    let tokens = ctx.tokens;
    let (tone, status, phase_color) = match step.status.as_str() {
        "done" => (Tone::Success, "done", tokens.text_muted),
        "in_progress" => (Tone::Accent, "in progress", tokens.accent_text),
        "blocked" => (Tone::Warning, "blocked", tokens.warning),
        "failed" => (Tone::Danger, "failed", tokens.danger),
        _ => (Tone::Muted, "pending", tokens.text_muted),
    };
    let (node_bg, node_border, node_fg) = if step.status == "pending" {
        (tokens.bg_surface, tokens.border_medium, tokens.text_muted)
    } else {
        tone.colors(tokens)
    };
    let glyph = match step.status.as_str() {
        "done" => Element::icon(IconKind::Check, node_fg, 9.0),
        "in_progress" => ctx.pulsing(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.accent_text.with_alpha(1.0))
                .with_radius(3.0),
            Wave::breathing(1.5),
        ),
        "failed" => Element::icon(IconKind::CircleAlert, node_fg, 9.0),
        _ => Element::icon(IconKind::Clock, node_fg, 9.0),
    };
    let node = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(18.0)
                .h(18.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(node_bg)
        .with_border(Border::new(1.0, node_border))
        .with_radius(9.0)
        .child(glyph);
    let mut rail = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w(18.0)
                .shrink(0.0)
                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center),
        )
        .child(node);
    if !last {
        rail = rail.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .w(1.0)
                        .grow(1.0)
                        .margin(Edges::new(4.0, 0.0, 2.0, 0.0)),
                )
                .with_background(tokens.border_subtle),
        );
    }
    let summary = strip_status_refs(&step.summary);
    let content = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(3.0)
                .padding(Edges::new(0.0, 0.0, if last { 0.0 } else { 14.0 }, 0.0)),
        )
        .child(
            Element::text(
                step.phase.to_uppercase(),
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::SemiBold,
                    line_height: 1.45,
                    color: phase_color,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.04),
        )
        .child(
            roger_kit::paragraph(summary.clone(), tokens.size_sm, tokens.text_primary, 1.5)
                .with_selectable(Selectable {
                    key: format!("inspector-step:{index}"),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                }),
        );
    Element::row(Role::ListItem)
        .with_test_id(format!("inspector-step-{index}"))
        .with_label(format!("{}: {summary}", step.phase))
        .with_value(status)
        .with_style(LayoutStyle::row().w_full().gap(12.0).align(Align::Stretch))
        .child(rail)
        .child(content)
}

fn raw_toggle(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let messages = messages(ctx, task);
    let summary = state.features.inspector.summaries.get(&task.id);
    let recorded: usize = messages.iter().map(|m| m.tool_calls.len()).sum();
    let live_count = recorded + live_tools(ctx, task).len();
    let tools = if live_count > 0 {
        live_count
    } else {
        summary.map_or(0, |s| s.tool_call_count)
    };
    let msg_count = if !messages.is_empty() {
        messages.len()
    } else {
        summary.map_or(0, |s| s.message_count)
    };
    let expanded = state.inspector_dialogue_expanded;
    let text = format_raw_log_toggle_label(expanded, tools, msg_count);
    let icon = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let id = "inspector-raw-toggle";
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let border = if hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let mut toggle = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_checked(Some(expanded))
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(11.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .with_action(UiAction::ToggleInspectorDialogue)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 13.0))
        .child(Element::icon(IconKind::Wrench, fg, 11.0))
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg));
    if !messages.is_empty() && tools > 0 {
        let noun = if messages.len() == 1 {
            "turn"
        } else {
            "turns"
        };
        toggle = toggle.child(text_line(
            format!("{} {noun}", messages.len()),
            tokens.size_2xs,
            tokens.text_muted,
        ));
    }
    Element::row(Role::Region)
        .with_label("Raw tool calls and dialogue")
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(toggle)
}

fn tool_row(ctx: &RenderCtx<'_>, call: &ToolCallRecord) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::ListItem)
        .with_label(call.title.clone())
        .with_value(call.status.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(8.0, 4.0))
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Wrench, tokens.text_muted, 11.0))
        .child(flexible(
            Element::text(
                call.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        ))
        .child(label(
            call.status.clone(),
            tokens.size_2xs,
            FontWeight::Regular,
            tokens.text_muted,
        ))
}

fn live_card(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let activity = state
        .live_activity
        .get(&task.id)
        .map_or("Working…", String::as_str);
    let bg = crate::features::settings::widgets::mix(tokens.bg_elevated, tokens.success, 0.10);
    let mut card = Element::column(Role::Region)
        .with_test_id("inspector-live")
        .with_label("Live tool calls")
        .with_value(activity)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(12.0, 10.0)),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, tokens.success.with_alpha(0.36)))
        .with_radius(tokens.radius_md)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center),
                )
                .child(Element::icon(IconKind::Loader2, tokens.text_primary, 12.0))
                .child(
                    label(
                        activity,
                        tokens.size_xs,
                        FontWeight::SemiBold,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                ),
        )
        .children(live_tools(ctx, task).iter().map(|c| tool_row(ctx, c)));
    if let Some(preview) = state.features.inspector.previews.get(&task.id) {
        card = card.child(wrapped(
            strip_status_refs(preview),
            tokens.size_xs,
            tokens.text_secondary,
        ));
    }
    card
}

fn message_row(ctx: &RenderCtx<'_>, task: &OrchTask, message: &OrchTaskMessage) -> Element {
    let tokens = ctx.tokens;
    let worker = message.role == "assistant";
    let who = if worker { "THREAD WORKER" } else { "PROMPT" };
    let model = worker
        .then(|| {
            let changes = ctx.state.task_model_changes(&task.id);
            let model = model_at(changes, &message.created_at, &task.model);
            format_task_model_label(model, ctx.state.features.settings.models.as_ref())
        })
        .filter(|model| !model.is_empty());
    let mut heading = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(
            label(who, tokens.size_2xs, FontWeight::SemiBold, tokens.text_muted)
                .with_letter_spacing_em(0.03),
        );
    if let Some(model) = model {
        let id = format!("inspector-message-model-{}", message.id);
        heading = heading.child(
            label(model, tokens.size_2xs, FontWeight::Regular, tokens.text_muted)
                .with_test_id(id),
        );
    }
    let mut column = Element::column(Role::ListItem)
        .with_test_id(format!("inspector-message-{}", message.id))
        .with_label(if worker { "Thread worker" } else { "Prompt" })
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(14.0, 12.0)),
        )
        .with_radius(tokens.radius_md)
        .with_background(if worker {
            tokens.bg_elevated
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(heading)
        .children(message.tool_calls.iter().map(|c| tool_row(ctx, c)));
    if !message.attachments.is_empty() {
        let images: Vec<roger_protocol::Attachment> = message
            .attachments
            .iter()
            .filter(|a| a.is_image || a.mime.starts_with("image/"))
            .cloned()
            .collect();
        let mut att_row = wrapping_row(6.0);
        att_row.style = att_row.style.w_full();
        for attachment in &message.attachments {
            let att_id = format!("inspector-msg-{}-att-{}", message.id, attachment.id);
            if let Some(index) = images.iter().position(|img| img.id == attachment.id) {
                let thumb = roger_core::Size::new(64.0, 48.0);
                att_row = att_row.child(
                    Element::image(attachment.url.clone(), thumb, roger_core::ObjectFit::Cover)
                        .with_test_id(att_id)
                        .with_role(Role::Button)
                        .with_label(format!("Preview {}", attachment.original_name))
                        .with_tooltip(attachment.original_name.clone())
                        .with_style(LayoutStyle::default().w(64.0).h(48.0).shrink(0.0))
                        .with_radius(tokens.radius_sm)
                        .with_focusable(true)
                        .with_cursor(CursorKind::Pointer)
                        .with_action(
                            roger_core::ShellAction::OpenLightbox {
                                images: images.clone(),
                                index,
                            }
                            .into(),
                        ),
                );
            } else {
                att_row = att_row.child(
                    Element::row(Role::Region)
                        .with_test_id(att_id)
                        .with_style(
                            LayoutStyle::row()
                                .gap(5.0)
                                .px(7.0)
                                .py(3.0)
                                .min_w(0.0)
                                .max_w_full()
                                .shrink(1.0)
                                .align(Align::Center),
                        )
                        .with_background(tokens.bg_chat)
                        .with_border(Border::new(1.0, tokens.border_subtle))
                        .with_radius(tokens.radius_sm)
                        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 11.0))
                        .child(
                            text_line(
                                attachment.original_name.clone(),
                                tokens.size_2xs,
                                tokens.text_secondary,
                            )
                            .ellipsis(),
                        ),
                );
            }
        }
        column = column.child(att_row);
    }
    if !message.content.is_empty() {
        let key = format!("msg-{}", message.id);
        let view = ctx.state.features.documents.view(&key);
        let events = |event: MdEvent| {
            Some(
                DocumentsAction::Event {
                    document: key.clone(),
                    task_id: Some(task.id.clone()),
                    chat_id: None,
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            size: tokens.size_base,
            line_height: 1.6,
            ..MarkdownView::new(&key)
        };
        column = column.child(markdown.view(&message.content, tokens));
    }
    column
}

fn stop_reason_text(reason: Option<LoopStopReason>) -> &'static str {
    match reason {
        Some(LoopStopReason::Passed) => "Loop passed",
        Some(LoopStopReason::MaxIterations) => "Loop stopped · Max iterations reached",
        Some(LoopStopReason::RepeatedFailure) => "Loop stopped · Repeated identical failure",
        Some(LoopStopReason::CheckTimeout) => "Loop stopped · Check timed out",
        Some(LoopStopReason::UserStopped) => "Loop stopped by user",
        Some(LoopStopReason::Cancelled) => "Loop cancelled",
        Some(LoopStopReason::TurnError) => "Loop stopped · Turn error",
        _ => "Loop stopped",
    }
}

fn check_duration(duration_ms: u64) -> String {
    if duration_ms < 1000 {
        format!("{duration_ms}ms")
    } else {
        format!("{:.1}s", duration_ms as f64 / 1000.0)
    }
}

fn loop_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let Some(config) = task.loop_config.as_ref() else {
        return Element::column(Role::Region);
    };
    let state = task.loop_state.as_ref();
    let active = describe_task_loop_badge(task).is_some_and(|badge| badge.active);
    let iteration = state.map_or(0, |s| s.iteration);
    let after_pass = state.is_some_and(|s| s.stop_after_current);
    let max = config.max_iterations;
    let heading = if active {
        let suffix = if state.is_some_and(|s| s.phase == LoopPhase::Checking) {
            " · Checking…"
        } else if after_pass {
            " · Stopping after pass"
        } else {
            ""
        };
        format!(
            "Loop active · Iteration {} of {max}{suffix}",
            iteration.max(1)
        )
    } else {
        let reason = stop_reason_text(state.and_then(|s| s.stop_reason));
        if iteration > 0 {
            format!("{reason} ({iteration}/{max})")
        } else {
            reason.to_string()
        }
    };
    let (kind, detail) = if config.mode == LoopMode::ShellCheck {
        ("Shell check", config.verify_command.as_deref())
    } else {
        ("Self-check", config.check_criteria.as_deref())
    };
    let meta = match detail.filter(|d| !d.is_empty()) {
        Some(detail) => format!("{kind}: {detail}"),
        None => kind.to_string(),
    };
    let (bg, border, icon_color) = match state.and_then(|s| s.stop_reason) {
        _ if active => (tokens.accent_soft, tokens.accent_border, tokens.accent_text),
        Some(LoopStopReason::Passed) => (
            tokens.success.with_alpha(0.12),
            tokens.success.with_alpha(0.36),
            tokens.success,
        ),
        Some(LoopStopReason::UserStopped | LoopStopReason::Cancelled) | None => (
            tokens.bg_surface,
            tokens.border_subtle,
            tokens.text_secondary,
        ),
        Some(_) => (
            tokens.warning.with_alpha(0.12),
            tokens.warning.with_alpha(0.36),
            tokens.warning,
        ),
    };
    let mut meta_row = wrapping_row(5.0);
    meta_row.style = meta_row.style.w_full();
    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        meta_row = meta_row.child(text_line(
            format!("{kind}:"),
            tokens.size_xs,
            tokens.text_secondary,
        ));
        if config.mode == LoopMode::ShellCheck {
            meta_row = meta_row.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(5.0, 1.0))
                            .align(Align::Center)
                            .min_w(0.0)
                            .max_w_full()
                            .shrink(1.0),
                    )
                    .with_background(tokens.bg_elevated)
                    .with_radius(tokens.radius_sm)
                    .child(mono_line(detail, tokens.size_2xs, tokens.text_primary).ellipsis()),
            );
        } else {
            meta_row = meta_row.child(flexible(wrapped(
                detail,
                tokens.size_xs,
                tokens.text_secondary,
            )));
        }
    } else {
        meta_row = meta_row.child(text_line(kind, tokens.size_xs, tokens.text_secondary));
    }
    let mut actions = Vec::new();
    if active {
        let stop = |graceful| {
            InspectorAction::StopLoop {
                task_id: task.id.clone(),
                graceful,
            }
            .into()
        };
        actions.push(
            xs_button(
                ctx,
                "inspector-loop-stop-after",
                "Stop after pass",
                ButtonVariant::Secondary,
                stop(true),
            )
            .with_disabled(after_pass),
        );
        actions.push(xs_button(
            ctx,
            "inspector-loop-stop",
            "Stop loop",
            ButtonVariant::Danger,
            stop(false),
        ));
    }
    let mut head = split_wrapping_row(8.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Start),
                )
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                                .shrink(0.0),
                        )
                        .child(Element::icon(IconKind::Repeat, icon_color, 12.0)),
                )
                .child(
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .grow(1.0)
                                .shrink(1.0)
                                .min_w(0.0)
                                .gap(2.0),
                        )
                        .child(
                            label(
                                heading.clone(),
                                tokens.size_xs,
                                FontWeight::SemiBold,
                                tokens.text_strong,
                            )
                            .ellipsis(),
                        )
                        .child(meta_row),
                ),
        )
        .children((!actions.is_empty()).then(|| wrapping_row(6.0).children(actions)));
    head.style = head.style.align(Align::Start);
    let mut column = Element::column(Role::Region)
        .with_test_id("inspector-loop")
        .with_label(heading)
        .with_value(meta)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(12.0, 9.0)),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(head);
    let Some(check) = state.and_then(|s| s.last_check.as_ref()) else {
        return column;
    };
    let outcome = if check.passed {
        "passed".to_string()
    } else if check.timed_out {
        "timed out".to_string()
    } else {
        match check.exit_code {
            Some(code) => format!("exit {code}"),
            None => "exit error".to_string(),
        }
    };
    let open = ctx.state.features.inspector.loop_output_open;
    let mut line = split_wrapping_row(8.0)
        .child(
            mono_line(
                format!(
                    "Last check (iter {}): {outcome} · {}",
                    check.iteration,
                    check_duration(check.duration_ms)
                ),
                tokens.size_2xs,
                tokens.text_secondary,
            )
            .ellipsis(),
        );
    line.style = line.style.padding(Edges::new(6.0, 0.0, 0.0, 0.0));
    if !check.output_tail.is_empty() {
        let tid = "inspector-loop-output-toggle";
        let hovered = ctx.is_hovered(tid);
        let focused = ctx.is_focused(tid);
        line = line.child(
            Element::row(Role::Button)
                .with_test_id(tid)
                .with_label(if open { "Hide output" } else { "Show output" })
                .with_checked(Some(open))
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_elevated
                })
                .with_border(Border::new(
                    1.0,
                    if focused {
                        tokens.focus_ring
                    } else if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(tokens.radius_sm)
                .with_action(InspectorAction::ToggleLoopOutput.into())
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .child(label(
                    if open { "Hide output" } else { "Show output" },
                    tokens.size_2xs,
                    FontWeight::Medium,
                    tokens.text_primary,
                )),
        );
    }
    column = column.child(roger_kit::divider(tokens)).child(line);
    if open && !check.output_tail.is_empty() {
        let mut out = roger_kit::scroll_area(ctx.ui, "inspector-loop-output-scroll", tokens)
            .with_test_id("inspector-loop-output")
            .with_label("Check output")
            .with_value(check.output_tail.clone())
            .with_background(tokens.bg_sidebar)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_sm)
            .child(Element::text(
                check.output_tail.trim_end(),
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            ));
        out.style.max_height = Dim::Px(220.0);
        out.style.padding = Edges::xy(10.0, 8.0);
        column = column.child(out);
    }
    column
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    Merging,
    Testing,
    Shipping,
    Conflicts,
    Queued,
    PushFailed,
    Ready,
    Parked,
    Resumed,
    Overridden,
}

fn merge_notice(task: &OrchTask) -> Option<Notice> {
    let status = task.status;
    Some(if task.merge_in_progress {
        Notice::Merging
    } else if status == OrchTaskStatus::Testing {
        Notice::Testing
    } else if status == OrchTaskStatus::Shipping {
        Notice::Shipping
    } else if task.conflict_resolution.is_some() && status == OrchTaskStatus::Running {
        Notice::Conflicts
    } else if task.merge_queued {
        Notice::Queued
    } else if task.merge_push_error.as_deref().is_some_and(|e| !e.is_empty()) {
        Notice::PushFailed
    } else if status == OrchTaskStatus::ReadyToShip
        && task.current_activity.as_deref().is_some_and(|a| !a.is_empty())
    {
        Notice::Ready
    } else if matches!(status, OrchTaskStatus::Paused | OrchTaskStatus::Queued) {
        Notice::Parked
    } else if is_resumed_after_restart(task) {
        Notice::Resumed
    } else if task.merged_at.is_some()
        && task
            .merge_check
            .as_ref()
            .is_some_and(|check| check.state == MergeCheckState::Overridden)
    {
        Notice::Overridden
    } else {
        return None;
    })
}

fn merge_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let Some(notice) = merge_notice(task) else {
        return Element::column(Role::Region);
    };
    let base = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .unwrap_or("main");
    let button = |id: &str, text: &str, variant, action: InspectorAction| {
        small_button(ctx, id, text, variant, None, action.into())
    };
    let cancel = || {
        button(
            "inspector-cancel-merge",
            "Cancel merge",
            ButtonVariant::Secondary,
            InspectorAction::CancelMerge(task.id.clone()),
        )
    };
    let cancellable = can_cancel_merge(task);
    let cancel_if_possible = || cancellable.then(cancel).into_iter().collect::<Vec<_>>();
    let notice_of = |tone, title: &str, message: &str, actions| {
        banner(ctx, "inspector-merge", tone, title, message, actions)
    };
    match notice {
        Notice::Merging => notice_of(
            Tone::Accent,
            "Merging…",
            &format!("Merging changes into {base} and cleaning up the worktree…"),
            Vec::new(),
        ),
        Notice::Testing => {
            let message = if cancellable {
                format!("Ships into {base} when testing finishes.")
            } else {
                "Final checks are still running.".to_string()
            };
            let mut actions = Vec::new();
            if task.worktree_path.is_some() {
                actions.push(button(
                    "inspector-ship-now",
                    "Ship now",
                    ButtonVariant::Primary,
                    InspectorAction::ShipNow(task.id.clone()),
                ));
            }
            actions.extend(cancel_if_possible());
            notice_of(Tone::Accent, "Testing", &message, actions)
        }
        Notice::Shipping => {
            let testing = testing_before_merge(task);
            let title = if testing.is_some() { "Testing" } else { "Shipping" };
            let message = testing.unwrap_or_else(|| format!("Waiting to merge into {base}…"));
            notice_of(Tone::Accent, title, &message, cancel_if_possible())
        }
        Notice::Overridden => notice_of(
            Tone::Warning,
            "Merged without passing tests",
            "You chose to merge although this thread's tests did not pass.",
            Vec::new(),
        ),
        Notice::Conflicts => {
            let message = if cancellable {
                format!(
                    "Merges into {base} once the conflicts are resolved and the checks pass."
                )
            } else {
                "Comes back for your review when the conflicts are resolved.".to_string()
            };
            notice_of(
                Tone::Accent,
                "Resolving conflicts",
                &message,
                cancel_if_possible(),
            )
        }
        Notice::Queued => notice_of(
            Tone::Accent,
            "Merge queued",
            &format!(
                "Ships into {base} after this thread finishes and its final checks end."
            ),
            vec![cancel()],
        ),
        Notice::PushFailed => notice_of(
            Tone::Warning,
            "Push to origin failed",
            task.merge_push_error.as_deref().unwrap_or_default(),
            vec![small_button(
                ctx,
                "inspector-retry-push",
                "Retry push",
                ButtonVariant::Primary,
                Some(IconKind::Upload),
                InspectorAction::RetryPush(task.id.clone()).into(),
            )],
        ),
        Notice::Ready => notice_of(
            Tone::Warning,
            "Ready to ship",
            &strip_status_refs(task.current_activity.as_deref().unwrap_or_default()),
            Vec::new(),
        ),
        Notice::Parked => parked_banner(ctx, task),
        Notice::Resumed => notice_of(
            Tone::Accent,
            "Resumed after restart",
            "Roger restarted while this thread was working, so it carried on by itself.",
            Vec::new(),
        ),
    }
}

fn parked_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let compute_paused = is_compute_paused_task(task);
    let queue_reason = task.queue_reason.as_deref().filter(|r| !r.is_empty());
    let compute_queued =
        !compute_paused && task.status == OrchTaskStatus::Queued && queue_reason.is_some();
    let (title, action) = if compute_paused {
        ("Paused for compute", "Resume now")
    } else if compute_queued {
        ("Queued for compute", "Start now")
    } else if task.status == OrchTaskStatus::Paused {
        ("Thread paused", "Resume thread")
    } else {
        ("Thread idle", "Resume thread")
    };
    let message = if compute_paused {
        queue_reason.unwrap_or(
            "Paused automatically while compute is above cap. Will resume once headroom returns.",
        )
    } else if let Some(reason) = queue_reason.filter(|_| compute_queued) {
        reason
    } else {
        task.current_activity
            .as_deref()
            .filter(|a| !a.is_empty())
            .unwrap_or("This thread is paused and not currently running.")
    };
    banner(
        ctx,
        "inspector-merge",
        Tone::Warning,
        title,
        &strip_status_refs(message),
        vec![small_button(
            ctx,
            "inspector-resume",
            action,
            ButtonVariant::Primary,
            Some(IconKind::Play),
            InspectorAction::Resume(task.id.clone()).into(),
        )],
    )
}
