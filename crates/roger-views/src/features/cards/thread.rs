use super::model_flag;
use super::note::flat_composer;
use super::shell::{
    body, checkout_progress_section, footer, head, heading, markdown, prose, CardButton,
};
use crate::features::composer::{Composer, Stop};
use crate::features::status_chips::relations_strip;
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, DockAction, Edges, FontKind, FontWeight,
    IconKind, InspectorAction, Role, Selectable, TextAlign, TextStyle, UiAction, Wave,
};
use roger_kit::{badge, divider, hstack, label, paragraph, spacer, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    OrchActivityStep, OrchActivitySummary, OrchTask, OrchTaskMessage, OrchTaskStatus,
    StatusRefTone, TaskCommand, ToolCallRecord,
};
use roger_state::features::composer::composer_field;
use roger_state::features::dock::can_resume;
use roger_state::logic::threads::activity::{
    format_activity_model_label, format_raw_log_toggle_label, is_waiting_task_status,
};
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::thread_blocking::is_thread_blocked;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::logic::threads::threads_hud::{describe_task_loop_badge, LoopBadgeTone};
use roger_state::DeckCard;

pub(super) fn status_ink(ctx: &RenderCtx<'_>, tone: StatusRefTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        StatusRefTone::Live | StatusRefTone::Done => tokens.success,
        StatusRefTone::Warn => tokens.warning,
        StatusRefTone::Fail => tokens.danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => tokens.text_muted,
    }
}

pub(super) fn thread_details(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let tokens = ctx.tokens;
    let mut details: Vec<Element> = Vec::new();
    if let Some(key) = assigned_issue_key(task) {
        details.push(
            crate::features::status_chips::issue_linked_text(
                ctx,
                key,
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: false,
                },
                false,
            )
            .with_tooltip(format!("This thread is assigned {key}")),
        );
    } else if let Some(ticket_id) = internal_ticket_id(task, &ctx.state.ticket_prefixes()) {
        details.push(
            Element::text(
                ticket_id,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_tooltip("Internal ticket"),
        );
    }
    if let Some(branch) = task.branch.as_deref().filter(|b| !b.is_empty()) {
        details.push(
            hstack(4.0)
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                .child(Element::text(
                    branch,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.3,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    } else if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
        details.push(label(project, 11.0, FontWeight::Regular, tokens.text_muted));
    }
    if let Some(loop_badge) = describe_task_loop_badge(task).filter(|badge| badge.active) {
        let tone = match loop_badge.tone {
            LoopBadgeTone::Accent => Tone::Accent,
            LoopBadgeTone::Success => Tone::Success,
            LoopBadgeTone::Warning => Tone::Warning,
            LoopBadgeTone::Danger => Tone::Danger,
            LoopBadgeTone::Neutral => Tone::Neutral,
        };
        details.push(
            badge(loop_badge.label, tone, tokens)
                .with_test_id("thread-loop-badge")
                .with_tooltip(loop_badge.detail),
        );
    }
    if let Some(flag) = model_flag(ctx, task) {
        details.push(flag);
    }
    details
}

fn live_step_row(ctx: &RenderCtx<'_>, index: usize, step: &OrchActivityStep, last: bool) -> Element {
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
                .w(16.0)
                .h(16.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(node_bg)
        .with_border(Border::new(1.0, node_border))
        .with_radius(8.0)
        .child(glyph);
    let mut rail = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w(16.0)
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
                        .margin(Edges::new(3.0, 0.0, 2.0, 0.0)),
                )
                .with_background(tokens.border_subtle),
        );
    }
    let summary = strip_status_refs(&step.summary).into_owned();
    let content = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0)
                .padding(Edges::new(0.0, 0.0, if last { 0.0 } else { 10.0 }, 0.0)),
        )
        .child(
            Element::text(
                step.phase.to_uppercase(),
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::SemiBold,
                    line_height: 1.4,
                    color: phase_color,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.04),
        )
        .child(paragraph(
            summary.clone(),
            12.5,
            tokens.text_primary,
            1.45,
        ));
    Element::row(Role::ListItem)
        .with_test_id(format!("thread-live-step-{index}"))
        .with_label(format!("{}: {summary}", step.phase))
        .with_value(status)
        .with_style(LayoutStyle::row().w_full().gap(10.0).align(Align::Stretch))
        .child(rail)
        .child(content)
}

fn live_tool_row(ctx: &RenderCtx<'_>, index: usize, call: &ToolCallRecord) -> Element {
    let tokens = ctx.tokens;
    let mut title = Element::text(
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
    .ellipsis();
    title.style.flex_grow = 1.0;
    title.style.flex_shrink = 1.0;
    title.style.min_width = Dim::Px(0.0);

    Element::row(Role::ListItem)
        .with_test_id(format!("thread-live-tool-{index}"))
        .with_label(call.title.clone())
        .with_value(call.status.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(8.0, 5.0))
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Wrench, tokens.text_muted, 11.0))
        .child(title)
        .child(label(
            call.status.clone(),
            tokens.size_2xs,
            FontWeight::Regular,
            tokens.text_muted,
        ))
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let tail: String = trimmed.chars().skip(count - max_chars).collect();
    format!("…{tail}")
}

fn card_activity_key(task_id: &str) -> String {
    format!("card-activity:{task_id}")
}

fn card_raw_log_key(task_id: &str) -> String {
    format!("card-raw-log:{task_id}")
}

pub(super) fn is_card_activity_open(ctx: &RenderCtx<'_>, task: &OrchTask) -> bool {
    let toggled = ctx
        .state
        .features
        .cards
        .expanded_previews
        .contains(&card_activity_key(&task.id));
    if task.status.is_live() {
        !toggled
    } else {
        toggled
    }
}

pub(super) fn toggle_card_activity_action(task_id: &str) -> UiAction {
    CardsAction::TogglePreview(card_activity_key(task_id)).into()
}

fn card_model_pill(ctx: &RenderCtx<'_>, summary: &OrchActivitySummary) -> Element {
    let tokens = ctx.tokens;
    let text = format_activity_model_label(summary);
    let accent = summary.source == "ai";
    let (bg, border, fg) = if accent {
        Tone::Accent.colors(tokens)
    } else {
        (tokens.bg_surface, tokens.border_subtle, tokens.text_muted)
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0)
        .child(label(text, tokens.size_2xs, FontWeight::Medium, fg))
}

fn card_message_row(ctx: &RenderCtx<'_>, index: usize, message: &OrchTaskMessage) -> Element {
    let tokens = ctx.tokens;
    let worker = message.role == "assistant";
    let who = if worker { "THREAD WORKER" } else { "PROMPT" };
    let mut column = Element::column(Role::ListItem)
        .with_test_id(format!("card-raw-message-{index}"))
        .with_label(if worker { "Thread worker" } else { "Prompt" })
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(12.0, 10.0))
                .shrink(0.0),
        )
        .with_radius(tokens.radius_md)
        .with_background(if worker {
            tokens.bg_elevated
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(
            label(who, tokens.size_2xs, FontWeight::SemiBold, tokens.text_muted)
                .with_letter_spacing_em(0.03),
        );
    for (tool_index, call) in message.tool_calls.iter().enumerate() {
        column = column.child(live_tool_row(ctx, tool_index, call));
    }
    let body_text = strip_status_refs(message.content.trim()).into_owned();
    if !body_text.is_empty() {
        column = column.child(paragraph(body_text, 12.0, tokens.text_primary, 1.45));
    }
    column
}

fn raw_log_section(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    summary: Option<&OrchActivitySummary>,
    live_tools: &[ToolCallRecord],
    live_preview: Option<&str>,
) -> Option<Element> {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let id = task.id.as_str();
    let messages = state
        .task_messages
        .get(id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let recorded: usize = messages.iter().map(|m| m.tool_calls.len()).sum();
    let live_count = recorded + live_tools.len();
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
    if tools == 0 && msg_count == 0 && live_tools.is_empty() && live_preview.is_none() {
        return None;
    }

    let key = card_raw_log_key(id);
    let expanded = state.features.cards.expanded_previews.contains(&key);
    let text = format_raw_log_toggle_label(expanded, tools, msg_count);
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let hovered = ctx.is_hovered("card-raw-log-toggle");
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
        .with_test_id("card-raw-log-toggle")
        .with_label(text.clone())
        .with_value(if expanded { "expanded" } else { "collapsed" })
        .with_checked(Some(expanded))
        .with_action(CardsAction::TogglePreview(key).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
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
        .child(Element::icon(chevron, fg, 13.0))
        .child(Element::icon(IconKind::Wrench, fg, 11.0))
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg));
    if !messages.is_empty() && tools > 0 {
        let noun = if messages.len() == 1 { "turn" } else { "turns" };
        toggle = toggle.child(label(
            format!("{} {noun}", messages.len()),
            tokens.size_2xs,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }

    let mut wrapper = Element::column(Role::Region)
        .with_label("Raw tool calls and dialogue")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).shrink(0.0))
                .child(toggle),
        );

    if expanded {
        let loading_detail = state.is_loading(TaskCommand::Detail {
            task_id: task.id.clone(),
        });
        let mut log_body = Element::column(Role::Region)
            .with_test_id("card-raw-log-body")
            .with_label("Raw tool log")
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
        if !live_tools.is_empty() || live_preview.is_some() {
            let mut live_box = Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(6.0)
                        .padding(Edges::xy(12.0, 10.0))
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(
                    label(
                        "LIVE TURN",
                        tokens.size_2xs,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    )
                    .with_letter_spacing_em(0.04),
                );
            for (index, call) in live_tools.iter().enumerate() {
                live_box = live_box.child(live_tool_row(ctx, index, call));
            }
            if let Some(preview) = live_preview {
                live_box = live_box.child(paragraph(
                    strip_status_refs(preview).into_owned(),
                    12.0,
                    tokens.text_secondary,
                    1.45,
                ));
            }
            log_body = log_body.child(live_box);
        }
        if messages.is_empty() {
            if loading_detail {
                log_body = log_body.child(prose(
                    "Loading raw tool log…",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ));
            } else if live_tools.is_empty() && live_preview.is_none() {
                log_body = log_body.child(prose(
                    "No tool calls recorded yet.",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ));
            }
        } else {
            for (index, message) in messages.iter().enumerate() {
                log_body = log_body.child(card_message_row(ctx, index, message));
            }
        }
        wrapper = wrapper.child(log_body);
    }

    Some(wrapper)
}

pub(super) fn card_activity_section(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let id = task.id.as_str();
    let summary = state.features.inspector.summaries.get(id);
    let commands = [false, true].map(|refresh| TaskCommand::ActivitySummary {
        task_id: task.id.clone(),
        refresh,
    });
    let loading_summary = commands.iter().any(|c| state.is_loading(c.clone()));
    let summary_error = commands.iter().find_map(|c| state.load_error(c.clone()));

    let non_empty = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };

    let mut section = Element::column(Role::Region)
        .with_test_id("thread-live-section")
        .with_label("Thread activity")
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0));

    let waiting = is_waiting_task_status(task.status);
    let show_focus = task.status.is_active() || waiting || task.status == OrchTaskStatus::Paused;
    if show_focus {
        let activity = if task.status.is_active() {
            non_empty(state.live_activity.get(id).map(String::as_str))
                .or_else(|| non_empty(task.current_activity.as_deref()))
                .or_else(|| non_empty(summary.and_then(|s| s.current_focus.as_deref())))
                .unwrap_or_else(|| format!("{}…", describe_thread_status(task).label))
        } else {
            non_empty(summary.and_then(|s| s.current_focus.as_deref()))
                .or_else(|| non_empty(task.current_activity.as_deref()))
                .unwrap_or_else(|| "Waiting for your input".to_string())
        };
        let activity = strip_status_refs(&activity).into_owned();
        let (badge_name, tone, live_indicator) = if task.status == OrchTaskStatus::Paused {
            ("PAUSED", Tone::Warning, false)
        } else if waiting {
            ("WAITING", Tone::Warning, false)
        } else {
            ("RIGHT NOW", Tone::Accent, true)
        };
        let (bg, border, fg) = tone.colors(tokens);
        let mut activity_text = paragraph(activity.clone(), 12.5, tokens.text_primary, 1.45)
            .with_selectable(Selectable {
                key: format!("thread-live:{id}"),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            });
        activity_text.style.flex_grow = 1.0;
        activity_text.style.flex_shrink = 1.0;
        activity_text.style.min_width = Dim::Px(0.0);

        let indicator = if live_indicator {
            ctx.pulsing(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                    .with_background(fg)
                    .with_radius(3.5),
                Wave::breathing(1.5),
            )
        } else {
            Element::icon(IconKind::Clock, fg, 11.0)
        };

        let live_strip = Element::row(Role::Region)
            .with_test_id("thread-live-status")
            .with_label(badge_name)
            .with_value(activity)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .padding(Edges::xy(12.0, 9.0))
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_md)
            .child(indicator)
            .child(
                label(badge_name, tokens.size_2xs, FontWeight::SemiBold, fg)
                    .with_letter_spacing_em(0.04)
                    .with_style(LayoutStyle::default().shrink(0.0)),
            )
            .child(activity_text);
        section = section.child(live_strip);
    }

    let live_tools = state
        .features
        .inspector
        .tool_calls
        .get(id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let live_preview = state
        .features
        .inspector
        .previews
        .get(id)
        .map(String::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());

    let has_summary_content = summary.is_some_and(|s| {
        !s.headline.trim().is_empty() || !s.steps.is_empty()
    });

    if let Some(summary) = summary.filter(|_| has_summary_content) {
        let mut head = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
            .child(
                Element::text(
                    "WHAT IT’S BEEN UP TO",
                    TextStyle {
                        font: FontKind::Sans,
                        size: tokens.size_2xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )
                .with_letter_spacing_em(0.05),
            )
            .child(card_model_pill(ctx, summary));
        if loading_summary {
            head = head
                .child(spacer())
                .child(label("Updating…", tokens.size_2xs, FontWeight::Regular, tokens.text_muted));
        }
        let mut card = Element::column(Role::Region)
            .with_test_id("thread-live-progress")
            .with_label("Current iteration progress")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(14.0, 12.0))
                    .gap(10.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(head);
        if !summary.headline.trim().is_empty() {
            card = card.child(
                prose(
                    strip_status_refs(&summary.headline),
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .with_test_id("thread-live-headline"),
            );
        }
        if !summary.steps.is_empty() {
            let total = summary.steps.len();
            let timeline = Element::column(Role::List)
                .with_label("Current iteration steps")
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .children(
                    summary
                        .steps
                        .iter()
                        .enumerate()
                        .map(|(index, step)| live_step_row(ctx, index, step, index + 1 == total)),
                );
            card = card.child(timeline);
        }
        if !live_tools.is_empty() || live_preview.is_some() {
            card = card.child(divider(tokens));
            let recent_start = live_tools.len().saturating_sub(3);
            for (index, call) in live_tools[recent_start..].iter().enumerate() {
                card = card.child(live_tool_row(ctx, index, call));
            }
            if let Some(preview) = live_preview {
                card = card.child(
                    paragraph(
                        truncate_preview(&strip_status_refs(preview), 220),
                        12.0,
                        tokens.text_secondary,
                        1.45,
                    )
                    .with_test_id("thread-live-preview"),
                );
            }
        }
        section = section.child(card);
    } else if !live_tools.is_empty() || live_preview.is_some() {
        let mut head = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
            .child(
                Element::text(
                    "RECENT ACTIVITY",
                    TextStyle {
                        font: FontKind::Sans,
                        size: tokens.size_2xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )
                .with_letter_spacing_em(0.05),
            );
        if loading_summary {
            head = head.child(spacer()).child(label(
                "Summarizing…",
                tokens.size_2xs,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        let mut card = Element::column(Role::Region)
            .with_test_id("thread-live-progress")
            .with_label("Recent activity")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(14.0, 12.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(head);
        let recent_start = live_tools.len().saturating_sub(4);
        for (index, call) in live_tools[recent_start..].iter().enumerate() {
            card = card.child(live_tool_row(ctx, index, call));
        }
        if let Some(preview) = live_preview {
            card = card.child(
                paragraph(
                    truncate_preview(&strip_status_refs(preview), 240),
                    12.0,
                    tokens.text_secondary,
                    1.45,
                )
                .with_test_id("thread-live-preview"),
            );
        }
        section = section.child(card);
    } else if loading_summary {
        section = section.child(
            prose(
                "Summarizing current progress…",
                12.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .with_test_id("thread-live-loading"),
        );
    } else if let Some(error) = summary_error {
        section = section.child(banner(
            ctx,
            "card-activity-error",
            Tone::Danger,
            "",
            error,
            vec![small_button(
                ctx,
                "card-activity-retry",
                "Retry",
                ButtonVariant::Secondary,
                None,
                InspectorAction::RefreshActivity(task.id.clone()).into(),
            )],
        ));
    }

    if let Some(raw) = raw_log_section(ctx, task, summary, live_tools, live_preview) {
        section = section.child(raw);
    }

    section
}

pub(super) fn previous_turn_summary_section(
    ctx: &RenderCtx<'_>,
    task_id: &str,
    body_content: Element,
) -> Element {
    let tokens = ctx.tokens;
    let key = format!("thread-prev-summary:{task_id}");
    let expanded = ctx.state.features.cards.expanded_previews.contains(&key);
    let hovered = ctx.is_hovered("thread-prev-summary-toggle");
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle = Element::row(Role::Button)
        .with_test_id("thread-prev-summary-toggle")
        .with_label("Previous turn summary")
        .with_value(if expanded { "expanded" } else { "collapsed" })
        .with_action(CardsAction::TogglePreview(key).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(12.0, 8.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(Element::icon(chevron, tokens.text_muted, 13.0))
        .child(label(
            "Previous turn summary",
            12.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(label(
            if expanded { "Hide" } else { "Show" },
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let mut wrapper = Element::column(Role::Region)
        .with_test_id("thread-prev-summary")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(toggle);
    if expanded {
        wrapper = wrapper.child(
            Element::column(Role::Region)
                .with_test_id("thread-prev-summary-body")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(14.0, 12.0))
                        .gap(8.0)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(body_content),
        );
    }
    wrapper
}

pub(super) fn card_chat_composer(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let id = task.id.as_str();
    let field = composer_field(id);
    let live = task.status.is_live();
    let running = task.status == OrchTaskStatus::Running;
    let title = strip_status_refs(&task.title);
    let props = Composer {
        field: &field,
        draft: id,
        value: ctx.state.field_text(&field),
        placeholder: if live {
            "Queue a follow-up for when this turn finishes…"
        } else {
            "Steer or follow up on this thread…"
        },
        lines: 1..=6,
        submit: DockAction::SendPaused(id.to_string()).into(),
        send_label: if live {
            "Queue follow-up"
        } else {
            "Send follow-up"
        },
        stop: running.then(|| Stop {
            label: "Stop thread",
            action: UiAction::StopActiveThread(task.id.clone()),
        }),
        catch_all: false,
    };
    let mut wrap = Element::column(Role::Region)
        .with_test_id("thread-card-composer")
        .with_label(format!("Follow up on {title}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(0.0, 22.0, 8.0, 22.0))
                .gap(6.0),
        );
    if !task.queued_messages.is_empty() {
        let count = task.queued_messages.len();
        let noun = if count == 1 {
            "follow-up queued"
        } else {
            "follow-ups queued"
        };
        wrap = wrap.child(
            Element::row(Role::Region)
                .with_test_id("thread-queued-count")
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .child(Element::icon(IconKind::Clock, tokens.text_muted, 11.0))
                .child(label(
                    format!("{count} {noun}"),
                    tokens.size_2xs,
                    FontWeight::Medium,
                    tokens.text_muted,
                )),
        );
    }
    wrap.child(flat_composer(ctx, &props))
}

pub fn build_thread_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let Some(task) = ctx.state.task_by_id(&card.task_id) else {
        return base;
    };
    let id = task.id.as_str();
    let status = describe_thread_status(task);
    let ink = status_ink(ctx, status.tone);

    let details = thread_details(ctx, task);

    let mut content = body(ctx, &format!("thread-body-{id}")).child(
        heading(ctx, &strip_status_refs(&task.title)).with_selectable(Selectable {
            key: format!("thread-title:{id}"),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        }),
    );
    content.style.flex_grow = 1.0;

    let activity_open = is_card_activity_open(ctx, task);
    if let Some(push_err) = task
        .merge_push_error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty() && task.acknowledged_at.as_deref().unwrap_or("").is_empty())
    {
        content = content.child(banner(
            ctx,
            "thread-card-push-error",
            Tone::Warning,
            "Merged, not pushed",
            push_err,
            Vec::new(),
        ));
    } else if task.status.is_live() {
        if activity_open {
            content = content.child(card_activity_section(ctx, task));
        }
    } else if task.status == OrchTaskStatus::Queued {
        if let Some(reason) = task
            .queue_reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            content = content.child(
                prose(reason, 12.5, FontWeight::Regular, tokens.text_muted).with_selectable(
                    Selectable {
                        key: format!("thread-queue:{id}"),
                        brk: BlockBreak::Paragraph,
                        ..Selectable::default()
                    },
                ),
            );
        }
        content = content.children(checkout_progress_section(ctx, task));
    }

    if !task.status.is_live() && activity_open {
        content = content.child(card_activity_section(ctx, task));
    }

    let summary = task.latest_summary.trim();
    if task.status.is_live() {
        if !summary.is_empty() {
            content = content.child(previous_turn_summary_section(
                ctx,
                id,
                markdown(ctx, &format!("thread-summary:{id}"), summary, Some(id)),
            ));
        } else if !task.goal.trim().is_empty() {
            content = content.child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
                    .child(
                        Element::text(
                            "GOAL",
                            TextStyle {
                                font: FontKind::Sans,
                                size: tokens.size_2xs,
                                weight: FontWeight::SemiBold,
                                line_height: 1.4,
                                color: tokens.text_muted,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .with_letter_spacing_em(0.05),
                    )
                    .child(markdown(
                        ctx,
                        &format!("thread-goal:{id}"),
                        task.goal.trim(),
                        Some(id),
                    )),
            );
        }
    } else if !summary.is_empty() {
        content = content.child(markdown(
            ctx,
            &format!("thread-summary:{id}"),
            summary,
            Some(id),
        ));
    } else if !task.goal.trim().is_empty() {
        content = content.child(markdown(
            ctx,
            &format!("thread-goal:{id}"),
            task.goal.trim(),
            Some(id),
        ));
    }

    let mut right_actions = Vec::new();
    if can_resume(task, false) {
        let resuming = ctx.state.is_loading(TaskCommand::Resume {
            task_id: id.to_string(),
            prompt: None,
        });
        right_actions.push(
            CardButton::new(
                "thread-resume",
                if resuming { "Resuming…" } else { "Resume" },
                DockAction::Resume(id.to_string()),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Play)
            .kbd("⌘1")
            .enabled(!resuming)
            .build(ctx),
        );
    } else if task.status == OrchTaskStatus::Queued && !is_thread_blocked(task) {
        let starting = ctx.state.is_loading(TaskCommand::StartNow {
            task_id: id.to_string(),
        });
        right_actions.push(
            CardButton::new(
                "thread-start-now",
                if starting { "Starting…" } else { "Start now" },
                DockAction::StartNow(id.to_string()),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Play)
            .kbd("⌘1")
            .enabled(!starting)
            .build(ctx),
        );
    }

    let actions = footer(
        vec![
            CardButton::new(
                "thread-dismiss",
                "Dismiss",
                UiAction::DismissDeckCard(card.id.clone()),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::X)
            .kbd("⌘2")
            .build(ctx),
            CardButton::new(
                "thread-open-activity",
                if activity_open {
                    "Hide activity"
                } else {
                    "Open activity"
                },
                toggle_card_activity_action(id),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::Activity)
            .build(ctx),
        ],
        right_actions,
    )
    .with_style(
        LayoutStyle::row()
            .w_full()
            .padding(Edges::new(12.0, 22.0, 14.0, 22.0))
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    );

    base.with_test_id("thread-card")
        .child(head(ctx, status.label, ink, details, (index, total)))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(card_chat_composer(ctx, task))
        .child(divider(tokens))
        .child(actions)
}

#[cfg(test)]
mod tests {
    use crate::render_view_with;
    use roger_core::{AccentName, CanvasMode, Size, ThemeMode, UiAction, ViewMode};
    use roger_kit::Interaction;
    use roger_protocol::{
        CheckoutFailure, CheckoutState, OrchEvent, OrchTask, OrchTaskStatus, Project, ServerEvent,
        WorkspaceRepo,
    };
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn queued_and_failed_cards_render_checkout_progress_and_recovery_actions() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.projects = vec![Project {
            id: "ws-1".to_string(),
            name: "Platform".to_string(),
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

        let mut task = OrchTask {
            id: "task-1".to_string(),
            title: "Add pagination".to_string(),
            status: OrchTaskStatus::Queued,
            project_id: Some("ws-1".to_string()),
            node_id: None,
            ..Default::default()
        };
        state.tasks.push(task.clone());
        state.thread_card_task_id = Some(task.id.clone());

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r1".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Ready {
                    path: "/tmp/web".to_string(),
                    reused: true,
                },
            },
        ));
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Cloning {
                    phase: "Receiving objects".to_string(),
                    percent: Some(64),
                },
            },
        ));

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();

        let cloning_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(cloning_frame
            .ui_tree
            .find_by_test_id("thread-checkout-progress")
            .is_some());
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-status-r1")
                .expect("r1 status")
                .label,
            "Ready"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-progress-r1")
                .expect("r1 progress")
                .label,
            "100%"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-status-r2")
                .expect("r2 status")
                .label,
            "Receiving objects, 64%"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-progress-r2")
                .expect("r2 progress")
                .label,
            "64%"
        );

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Failed {
                    reason: CheckoutFailure::NoAccess,
                    message: "Repository access denied".to_string(),
                },
            },
        ));
        let no_access_frame = render_view_with(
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
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-error-message")
                .expect("error message")
                .label,
            "Repository access denied"
        );
        assert_eq!(
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-sign-in-gh")
                .expect("sign in button")
                .label,
            "Sign in on this Mac"
        );
        assert_eq!(
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-retry")
                .expect("retry button")
                .label,
            "Try again"
        );

        task.status = OrchTaskStatus::Failed;
        task.error = Some("Checkout failed".to_string());
        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task,
        }));
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Failed {
                    reason: CheckoutFailure::FolderBlocked,
                    message: "Target folder is not empty".to_string(),
                },
            },
        ));
        let blocked_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(blocked_frame
            .ui_tree
            .find_by_test_id("checkout-sign-in-gh")
            .is_none());
        assert_eq!(
            blocked_frame
                .ui_tree
                .find_by_test_id("checkout-retry")
                .expect("clone again button")
                .label,
            "Clone again"
        );
    }

    #[test]
    fn building_card_shows_live_status_steps_and_collapses_previous_summary() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

        let task = OrchTask {
            id: "otask_live_1".to_string(),
            title: "Check Bluetooth connection".to_string(),
            status: OrchTaskStatus::Running,
            latest_summary: "## LAN Scan Result\nFound 3 devices on local subnet.".to_string(),
            current_activity: Some("Scanning Bluetooth peripherals…".to_string()),
            loop_config: Some(roger_protocol::OrchLoopConfig {
                mode: roger_protocol::LoopMode::ShellCheck,
                max_iterations: 5,
                ..Default::default()
            }),
            loop_state: Some(roger_protocol::OrchLoopState {
                iteration: 2,
                phase: roger_protocol::LoopPhase::Running,
                ..Default::default()
            }),
            ..Default::default()
        };
        state.tasks.push(task.clone());
        state.apply_action(roger_core::DockAction::Open(task.id.clone()).into());

        let effects = state.take_effects();
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                roger_state::BackendEffect::Api(cmd)
                    if matches!(
                        cmd.as_ref(),
                        roger_protocol::ApiCommand::Task(
                            roger_protocol::TaskCommand::ActivitySummary { task_id, refresh: false }
                        ) if task_id == "otask_live_1"
                    )
            )),
            "opening a live thread card should request its activity summary"
        );

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::TaskActivitySummaryUpdated {
                summary: roger_protocol::OrchActivitySummary {
                    task_id: task.id.clone(),
                    headline: "Probing Bluetooth adapters and GATT services".to_string(),
                    current_focus: Some("Querying CoreBluetooth peripherals".to_string()),
                    steps: vec![
                        roger_protocol::OrchActivityStep {
                            phase: "Explore".to_string(),
                            summary: "Checked local Bluetooth controller state".to_string(),
                            status: "done".to_string(),
                        },
                        roger_protocol::OrchActivityStep {
                            phase: "Probe".to_string(),
                            summary: "Scanning nearby BLE peripherals".to_string(),
                            status: "in_progress".to_string(),
                        },
                    ],
                    source: "ai".to_string(),
                    model: None,
                    cached: false,
                    fingerprint: "fp-1".to_string(),
                    message_count: 2,
                    tool_call_count: 3,
                    updated_at: "2026-12-29T14:00:00Z".to_string(),
                },
            },
        ));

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
        let live_status = frame
            .ui_tree
            .find_by_test_id("thread-live-status")
            .expect("live status strip");
        assert_eq!(
            live_status.value.as_deref(),
            Some("Scanning Bluetooth peripherals…")
        );
        assert!(frame.ui_tree.find_by_test_id("thread-loop-badge").is_some());
        assert!(frame.ui_tree.find_by_test_id("thread-live-progress").is_some());
        assert!(frame.ui_tree.find_by_test_id("thread-live-step-0").is_some());
        assert!(frame.ui_tree.find_by_test_id("thread-live-step-1").is_some());
        let toggle = frame
            .ui_tree
            .find_by_test_id("thread-prev-summary-toggle")
            .expect("previous turn summary toggle");
        assert_eq!(toggle.value.as_deref(), Some("collapsed"));
        assert!(frame.ui_tree.find_by_test_id("thread-prev-summary-body").is_none());

        state.apply_action(
            roger_core::CardsAction::TogglePreview("thread-prev-summary:otask_live_1".to_string())
                .into(),
        );
        let expanded_frame = render_view_with(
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
            expanded_frame
                .ui_tree
                .find_by_test_id("thread-prev-summary-toggle")
                .expect("toggle")
                .value
                .as_deref(),
            Some("expanded")
        );
        assert!(expanded_frame
            .ui_tree
            .find_by_test_id("thread-prev-summary-body")
            .is_some());

        let raw_toggle = expanded_frame
            .ui_tree
            .find_by_test_id("card-raw-log-toggle")
            .expect("raw tool log toggle on card");
        assert_eq!(raw_toggle.value.as_deref(), Some("collapsed"));
        assert!(expanded_frame
            .ui_tree
            .find_by_test_id("card-raw-log-body")
            .is_none());

        state.apply_action(
            roger_core::CardsAction::TogglePreview("card-raw-log:otask_live_1".to_string()).into(),
        );
        let raw_effects = state.take_effects();
        assert!(
            raw_effects.iter().any(|effect| matches!(
                effect,
                roger_state::BackendEffect::Api(cmd)
                    if matches!(
                        cmd.as_ref(),
                        roger_protocol::ApiCommand::Task(
                            roger_protocol::TaskCommand::Detail { task_id }
                        ) if task_id == "otask_live_1"
                    )
            )),
            "expanding raw tool log on card should fetch task detail"
        );
        let raw_expanded_frame = render_view_with(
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
            raw_expanded_frame
                .ui_tree
                .find_by_test_id("card-raw-log-toggle")
                .expect("raw toggle")
                .value
                .as_deref(),
            Some("expanded")
        );
        assert!(raw_expanded_frame
            .ui_tree
            .find_by_test_id("card-raw-log-body")
            .is_some());
        assert!(raw_expanded_frame
            .ui_tree
            .find_by_test_id("thread-card-composer")
            .is_some());
        assert_eq!(state.inspector_task_id, None);
    }

    #[test]
    fn building_card_shows_live_tools_before_summary_and_testing_card_shows_live_section() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

        let building = OrchTask {
            id: "otask_build_tools".to_string(),
            title: "Run live diagnostics".to_string(),
            status: OrchTaskStatus::Running,
            current_activity: Some("Running cargo nextest…".to_string()),
            ..Default::default()
        };
        state.tasks.push(building.clone());
        state.thread_card_task_id = Some(building.id.clone());
        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskProgress {
            task_id: building.id.clone(),
            activity: "Running cargo nextest…".to_string(),
            tool_call: Some(roger_protocol::ToolCallRecord {
                id: "tc-1".to_string(),
                kind: "command".to_string(),
                title: "cargo nextest run -p roger-views".to_string(),
                status: "running".to_string(),
                input: None,
                output: None,
                diff: None,
            }),
            delta_preview: Some("Compiling roger-views v0.1.0".to_string()),
        }));

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();

        let build_frame = render_view_with(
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
            build_frame
                .ui_tree
                .find_by_test_id("thread-live-status")
                .expect("live status")
                .value
                .as_deref(),
            Some("Running cargo nextest…")
        );
        assert!(build_frame.ui_tree.find_by_test_id("thread-live-tool-0").is_some());
        assert!(build_frame.ui_tree.find_by_test_id("thread-live-preview").is_some());

        let testing = OrchTask {
            id: "otask_testing_1".to_string(),
            title: "Verify Bluetooth handshake".to_string(),
            status: OrchTaskStatus::Testing,
            current_activity: Some("Checking (2/5)…".to_string()),
            latest_summary: "Previous iteration finished initial scan.".to_string(),
            ..Default::default()
        };
        state.tasks = vec![testing.clone()];
        state.thread_card_task_id = None;
        state.apply_action(UiAction::SelectDeckIndex(0));

        let testing_frame = render_view_with(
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
            testing_frame
                .ui_tree
                .find_by_test_id("thread-live-status")
                .expect("testing live status")
                .value
                .as_deref(),
            Some("Checking (2/5)…")
        );
        assert_eq!(
            testing_frame
                .ui_tree
                .find_by_test_id("thread-prev-summary-toggle")
                .expect("testing prev summary collapsed")
                .value
                .as_deref(),
            Some("collapsed")
        );
    }
}
