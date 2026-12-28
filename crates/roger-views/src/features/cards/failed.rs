use super::model_flag;
use super::shell::{body, checkout_progress_section, footer, head, heading, prose, CardButton};
use crate::features::status_chips::{relations_strip, status_chip};
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, DockAction, Edges, FontKind, FontWeight, IconKind, InspectorTab, Role,
    Selectable, SetupStep, TextAlign, TextStyle, UiAction,
};
use roger_kit::{badge, divider, hstack, label, mono_line, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{AutofixLinkState, OrchAutofixLink, TaskCommand};
use roger_state::logic::integrations::engine_setup::needs_setup;
use roger_state::logic::threads::assignments::{
    assigned_issue_key, internal_ticket_id, is_auto_fix_task,
};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::DeckCard;

const MAX_LOOP_TAIL_LINES: usize = 6;

pub fn build_failed_card(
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

    let mut details: Vec<Element> = Vec::new();
    if is_auto_fix_task(task) {
        details.push(badge("Auto-fix", Tone::Accent, tokens));
    }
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
    if let Some(flag) = model_flag(ctx, task) {
        details.push(flag);
    }

    let raw_error = task
        .error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or("This thread stopped with an error.");
    let error_text = strip_status_refs(raw_error).into_owned();
    let mut banner_actions = Vec::new();
    if needs_setup(raw_error) {
        banner_actions.push(small_button(
            ctx,
            "failed-open-setup",
            "Open setup",
            ButtonVariant::Primary,
            None,
            UiAction::OpenSetup(SetupStep::default()),
        ));
    }

    let mut content = body(ctx, &format!("failed-body-{id}"))
        .child(
            heading(ctx, &strip_status_refs(&task.title)).with_selectable(Selectable {
                key: format!("failed-title:{id}"),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            }),
        )
        .child(banner(
            ctx,
            "failed-card-error",
            Tone::Danger,
            "Thread failed",
            &error_text,
            banner_actions,
        ))
        .children(checkout_progress_section(ctx, task))
        .children(
            task.autofix_link
                .as_ref()
                .map(|link| autofix_link_row(ctx, "failed-card-autofix-link", "failed-autofix-chip", link)),
        );

    let failed_tail = task
        .loop_state
        .as_ref()
        .and_then(|state| state.last_check.as_ref())
        .filter(|check| !check.passed && !check.output_tail.trim().is_empty())
        .map(|check| {
            let lines: Vec<&str> = check.output_tail.trim().lines().collect();
            let start = lines.len().saturating_sub(MAX_LOOP_TAIL_LINES);
            lines[start..].join("\n")
        });
    if let Some(tail) = failed_tail {
        content = content.child(
            Element::column(Role::CodeBlock)
                .with_test_id("failed-loop-output")
                .with_label("Last check output")
                .with_style(LayoutStyle::column().w_full().p(10.0).shrink(0.0))
                .with_background(tokens.bg_chat)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(
                    mono_line(tail, tokens.size_xs, tokens.text_secondary).with_selectable(
                        Selectable {
                            key: format!("failed-loop:{id}"),
                            brk: BlockBreak::Paragraph,
                            ..Selectable::default()
                        },
                    ),
                ),
        );
    }

    let summary = strip_status_refs(task.latest_summary.trim()).into_owned();
    if !summary.is_empty() && summary != error_text {
        content = content.child(
            prose(summary, 13.0, FontWeight::Regular, tokens.text_secondary).with_selectable(
                Selectable {
                    key: format!("failed-summary:{id}"),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                },
            ),
        );
    } else if !task.goal.trim().is_empty() {
        let goal = strip_status_refs(task.goal.trim()).into_owned();
        content = content.child(
            prose(goal, 12.5, FontWeight::Regular, tokens.text_muted).with_selectable(
                Selectable {
                    key: format!("failed-goal:{id}"),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                },
            ),
        );
    }

    let retrying = ctx.state.is_loading(TaskCommand::Resume {
        task_id: id.to_string(),
        prompt: None,
    });
    let actions = footer(
        vec![
            CardButton::new(
                "failed-dismiss",
                "Dismiss",
                UiAction::DismissDeckCard(card.id.clone()),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::X)
            .kbd("⌘2")
            .build(ctx),
            CardButton::new(
                "failed-open-activity",
                "Open activity",
                UiAction::OpenInspector {
                    task_id: id.to_string(),
                    tab: InspectorTab::Activity,
                },
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::Activity)
            .build(ctx),
        ],
        vec![CardButton::new(
            "failed-retry",
            if retrying { "Retrying…" } else { "Retry" },
            DockAction::Resume(id.to_string()),
        )
        .variant(ButtonVariant::Primary)
        .icon(IconKind::RotateCcw)
        .kbd("⌘1")
        .enabled(!retrying)
        .build(ctx)],
    )
    .with_style(
        LayoutStyle::row()
            .w_full()
            .padding(Edges::new(12.0, 22.0, 14.0, 22.0))
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    );

    base.with_test_id("failed-card")
        .child(head(ctx, "Failed", tokens.danger, details, (index, total)))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(actions)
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
            "Resumes after backend reload",
        ),
    };
    let written = ctx.state.format_source_thread_ref(&link.task_id);
    Element::row(Role::Region)
        .with_test_id(test_id)
        .with_label(format!("{status_text} · {hint_text}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(12.0, 8.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(label(status_text, 12.0, FontWeight::SemiBold, status_color))
        .child(status_chip(ctx, chip_prefix, &link.task_id, &written))
        .child(label(hint_text, 11.5, FontWeight::Regular, tokens.text_muted))
}
