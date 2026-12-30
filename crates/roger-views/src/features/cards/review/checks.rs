use crate::features::cards::artifacts::{
    test_results_badge_style, test_results_failing_preview,
};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorAction,
    InspectorTab, Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::{label, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::logic::review::checks::{
    dedup_checks_against_test_results, review_checks, ReviewCheckItem, ReviewCheckTarget,
    ReviewCheckTone,
};
use roger_state::logic::threads::test_results::ParsedTestResults;
use std::borrow::Cow;

pub(super) fn checks_strip(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    test_artifacts: &[&OrchArtifact],
    outcome_pending: bool,
) -> Option<Element> {
    let run = ctx.state.card_run(&task.id);
    let parsed_entries: Vec<(&OrchArtifact, Option<Cow<'_, ParsedTestResults>>)> = test_artifacts
        .iter()
        .map(|artifact| (*artifact, ctx.state.parsed_test_results(artifact)))
        .collect();
    let parsed_refs: Vec<&ParsedTestResults> = parsed_entries
        .iter()
        .filter_map(|(_, parsed)| parsed.as_deref())
        .collect();
    let mut items = dedup_checks_against_test_results(
        review_checks(task, run.as_deref()),
        task,
        run.as_deref(),
        &parsed_refs,
    );
    if outcome_pending {
        items.retain(|item| item.id != "loop-check" || item.tone == ReviewCheckTone::Accent);
    }
    if items.is_empty() && parsed_entries.is_empty() {
        return None;
    }
    let mut chips: Vec<Element> = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| check_chip(ctx, task, index, &item))
        .collect();
    let mut failure_blocks: Vec<Element> = Vec::new();
    for (artifact, parsed) in &parsed_entries {
        chips.push(test_results_chip(ctx, artifact, parsed.as_deref()));
        if let Some(parsed) = parsed.as_deref() {
            if let Some(block) = test_results_failing_preview(ctx, artifact, parsed, false) {
                failure_blocks.push(block);
            }
        }
    }
    let strip = Element::row(Role::Region)
        .with_test_id("review-checks-strip")
        .with_label("Checks")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0)
                .clip(),
        )
        .children(chips);
    if failure_blocks.is_empty() {
        return Some(strip);
    }
    Some(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
            .child(strip)
            .children(failure_blocks),
    )
}

fn test_results_chip(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    parsed: Option<&ParsedTestResults>,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("review-test-results-{}", artifact.id);
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let (summary, icon, tone) = match parsed {
        Some(parsed) => {
            let (icon, tone) = test_results_badge_style(parsed.outcome);
            (parsed.pill_summary(), icon, tone)
        }
        None => (artifact.title.clone(), IconKind::CheckCircle2, None),
    };
    let (bg, border_color, icon_color, detail_color) = match tone {
        Some(tone) => {
            let (bg, border, fg) = tone.colors(tokens);
            (
                if hovered || focused {
                    bg.with_alpha(0.24)
                } else {
                    bg
                },
                border,
                fg,
                fg,
            )
        }
        None => (
            if hovered || focused {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            tokens.border_subtle,
            tokens.text_muted,
            tokens.text_muted,
        ),
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered && tone.is_none() {
        tokens.border_medium
    } else {
        border_color
    };
    let show_title = parsed.is_some() && !artifact.title.trim().is_empty();
    let accessible = if show_title {
        format!("{}: {summary}", artifact.title)
    } else {
        summary.clone()
    };
    let mut tooltip = format!("{} — {summary}", artifact.title);
    if let Some(cmd) = parsed.and_then(|p| p.command.as_deref()) {
        tooltip.push('\n');
        tooltip.push_str(cmd);
    }
    if let Some(note) = parsed.and_then(|p| p.count_note.as_deref()) {
        tooltip.push('\n');
        tooltip.push_str(note);
    }
    if let Some(reason) = parsed.and_then(|p| p.unparsed_reason.as_deref()) {
        tooltip.push('\n');
        tooltip.push_str(reason);
    }
    tooltip.push_str("\nClick to inspect test results");
    let mut chip = Element::row(Role::Button)
        .with_test_id(&id)
        .with_label(accessible)
        .with_tooltip(tooltip)
        .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .gap(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(10.0)
        .child(Element::icon(icon, icon_color, 11.0));
    if show_title {
        let short_title = match artifact.title.char_indices().nth(24) {
            Some((end, _)) => format!("{}…", &artifact.title[..end]),
            None => artifact.title.clone(),
        };
        chip = chip
            .child(
                label(
                    short_title,
                    11.5,
                    FontWeight::Medium,
                    if hovered {
                        tokens.text_strong
                    } else if matches!(tone, Some(Tone::Danger)) {
                        detail_color
                    } else {
                        tokens.text_primary
                    },
                )
                .ellipsis(),
            )
            .child(label("·", 11.0, FontWeight::Regular, detail_color.with_alpha(0.65)));
    }
    chip.child(
        Element::text(
            summary,
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: detail_color,
                align: TextAlign::Left,
                wrap: false,
            },
        )
        .ellipsis(),
    )
}

fn check_chip(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    index: usize,
    item: &ReviewCheckItem,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("review-check-{index}");
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let (icon, icon_color, border_color, detail_color) = match item.tone {
        ReviewCheckTone::Success => (
            IconKind::Check,
            tokens.success,
            tokens.border_subtle,
            tokens.text_muted,
        ),
        ReviewCheckTone::Danger => (
            IconKind::X,
            tokens.danger,
            tokens.danger.with_alpha(0.35),
            tokens.danger,
        ),
        ReviewCheckTone::Warning => (
            IconKind::AlertTriangle,
            tokens.warning,
            tokens.warning.with_alpha(0.35),
            tokens.warning,
        ),
        ReviewCheckTone::Accent => (
            IconKind::Clock,
            tokens.accent_text,
            tokens.border_subtle,
            tokens.text_muted,
        ),
        ReviewCheckTone::Neutral => (
            IconKind::Terminal,
            tokens.text_muted,
            tokens.border_subtle,
            tokens.text_muted,
        ),
    };
    let action = match item.target {
        ReviewCheckTarget::Steps => InspectorAction::OpenSteps(task.id.clone()).into(),
        ReviewCheckTarget::Run => UiAction::OpenInspector {
            task_id: task.id.clone(),
            tab: InspectorTab::Run,
        },
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_medium
    } else {
        border_color
    };
    let bg = if hovered || focused {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let accessible = if item.detail.is_empty() {
        item.label.clone()
    } else {
        format!("{}: {}", item.label, item.detail)
    };
    let mut chip = Element::row(Role::Button)
        .with_test_id(&id)
        .with_label(accessible)
        .with_tooltip(item.tooltip.clone())
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .gap(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(10.0)
        .child(Element::icon(icon, icon_color, 11.0))
        .child(
            label(
                item.label.clone(),
                11.5,
                FontWeight::Medium,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
            )
            .ellipsis(),
        );
    if !item.detail.is_empty() {
        chip = chip.child(
            Element::text(
                item.detail.clone(),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: detail_color,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    }
    chip
}
