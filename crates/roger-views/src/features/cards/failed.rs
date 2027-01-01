use super::card_header::{card_header, CardHeader};
use super::controls::{open_work_button, thread_controls};
use super::live::parent_line;
use super::{tool_buttons, tool_note};
use super::shell::{
    body, checkout_progress_section, footer, markdown, CardButton};
use super::progress::progress;
use super::steps::steps;
use super::thread::follow_up_dock;
use crate::features::status_chips::{relations_strip, status_chip};
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, DockAction, Edges, FontWeight, IconKind, Role, Selectable,
    SetupStep, UiAction,
};
use roger_kit::{divider, label, mono_line, wrapping_row, ButtonVariant, Tone};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{AutofixLinkState, OrchAutofixLink, TaskCommand, OPEN_SETUP_SUFFIX};
use roger_state::logic::integrations::engine_setup::needs_setup;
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

    let raw_error = task
        .error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or("This thread stopped with an error.");
    let mut error_text = strip_status_refs(raw_error).into_owned();
    let mut banner_actions = Vec::new();
    let offer = ctx.state.failed_tool_offer(task);
    if offer.is_some() {
        if let Some(problem) = error_text.strip_suffix(OPEN_SETUP_SUFFIX) {
            error_text = problem.trim_end().to_string();
        }
    } else if needs_setup(raw_error) {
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
        .children(parent_line(ctx, task))
        .child(banner(
            ctx,
            "failed-card-error",
            Tone::Danger,
            "Thread failed",
            &error_text,
            banner_actions,
        ))
        .children(
            offer
                .as_ref()
                .and_then(|offer| tool_note(ctx, "failed", offer)),
        )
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

    let summary = task.latest_summary.trim();
    if !summary.is_empty() && strip_status_refs(summary) != error_text {
        content = content.child(markdown(ctx, &format!("failed-summary:{id}"), summary, Some(id)));
    } else if !task.goal.trim().is_empty() {
        let key = format!("failed-goal:{id}");
        content = content.child(markdown(ctx, &key, task.goal.trim(), Some(id)));
    }

    content = content
        .children(thread_controls(ctx, task, |_| true))
        .children(progress(ctx, task))
        .child(steps(ctx, task));

    let retrying = ctx.state.is_loading(TaskCommand::Resume {
        task_id: id.to_string(),
        prompt: None,
    });
    let mut forward = offer
        .as_ref()
        .map(|offer| tool_buttons(ctx, "failed", offer, Some("⌘1")))
        .unwrap_or_default();
    let retry = CardButton::new(
        "failed-retry",
        if retrying { "Retrying…" } else { "Retry" },
        DockAction::Resume(id.to_string()),
    )
    .icon(IconKind::RotateCcw)
    .enabled(!retrying);
    let retry = if forward.is_empty() {
        retry.variant(ButtonVariant::Primary).kbd("⌘1")
    } else {
        retry
    };
    forward.insert(0, retry.build(ctx));
    let mut actions = footer(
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
            open_work_button(ctx, task),
        ],
        forward,
    );
    actions.style.padding = Edges::new(12.0, 22.0, 14.0, 22.0);

    base.with_test_id("failed-card")
        .child(card_header(
            ctx,
            CardHeader::new(ctx, card, "Failed", tokens.danger, (index, total)),
        ))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(follow_up_dock(ctx, task))
        .child(actions)
}

pub(crate) fn autofix_link_row(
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
