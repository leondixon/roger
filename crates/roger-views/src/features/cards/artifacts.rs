use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactStageAction, Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    InspectorAction, InspectorTab, Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::{label, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchDecision};
use roger_state::features::cards::ExplainerStatus;
use roger_state::logic::review::review_card::{
    review_guide_tooltip, should_recommend_review_guide, DiffSizeStats,
};
use roger_state::logic::threads::design_canvas::artifact_kind_label;
use roger_state::logic::threads::shell_script::is_shell_script_artifact;
use roger_state::logic::threads::test_results::{ParsedTestResults, TestOutcome};
use roger_state::logic::threads::video::is_video_artifact;

const TITLE_CHARS: usize = 42;

pub(crate) fn artifact_display_icon(artifact: &OrchArtifact) -> IconKind {
    if is_shell_script_artifact(artifact, None) {
        return IconKind::Terminal;
    }
    if is_video_artifact(artifact) {
        return IconKind::Film;
    }
    match artifact.kind.as_str() {
        "spec" => IconKind::FileCode2,
        "design" | "mockup" => IconKind::LayoutTemplate,
        "mermaid" => IconKind::Network,
        "script" => IconKind::Terminal,
        "image" => IconKind::Image,
        "video" => IconKind::Film,
        "diff" => IconKind::GitCompare,
        "review_guide" => IconKind::ListChecks,
        "test_results" => IconKind::CheckCircle2,
        "url" => IconKind::ExternalLink,
        _ => IconKind::FileText,
    }
}

#[derive(Default)]
pub struct ArtifactStage<'a> {
    pub leading: Option<Element>,
    pub artifacts: Vec<&'a OrchArtifact>,
    pub explainer: Option<&'a ExplainerStatus>,
    pub explain: Option<UiAction>,
    pub can_generate: bool,
    pub diff: Option<DiffPills<'a>>,
    pub hidden: usize,
    pub open_all: Option<UiAction>,
}

pub struct DiffPills<'a> {
    pub task_id: &'a str,
    pub stats: Option<DiffSizeStats>,
    pub guide_count: Option<usize>,
}

fn padded(stage: Element) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 8.0))
                .shrink(0.0),
        )
        .child(stage)
}

pub fn build_plan_artifact_stage_content(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    task_id: &str,
    on_document_step: bool,
    older_pinned: bool,
) -> Option<Element> {
    let spec = ctx.state.plan_artifact(&decision.id, task_id);
    let document = spec.filter(|spec| ctx.state.artifact_text(&spec.id).is_some());
    match document {
        Some(_) if !on_document_step => None,
        _ => pills_of_decision_stage(
            ctx,
            decision,
            document.map(|spec| spec.id.as_str()),
            older_pinned,
        ),
    }
}

pub fn build_plan_artifact_stage(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    task_id: &str,
    on_document_step: bool,
) -> Option<Element> {
    build_plan_artifact_stage_content(ctx, decision, task_id, on_document_step, false).map(padded)
}

pub fn build_decision_artifact_stage(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
) -> Option<Element> {
    pills_of_decision_stage(ctx, decision, None, false).map(padded)
}

pub(super) fn plan_older_button(ctx: &RenderCtx<'_>, decision: &OrchDecision) -> Option<Element> {
    let shown = ctx
        .state
        .card_artifacts(&decision.task_id, Some(&decision.id))?;
    let latest = shown.latest.clone().filter(|_| shown.hidden > 0)?;
    let open_all = InspectorAction::OpenAllArtifacts(latest).into();
    Some(older_button(ctx, shown.hidden, open_all).0)
}

fn older_button(ctx: &RenderCtx<'_>, hidden: usize, open_all: UiAction) -> (Element, f32) {
    let noun = if hidden == 1 { "artifact" } else { "artifacts" };
    let more = more_button(ctx, "stage-more", &format!("+{hidden} older"), open_all);
    let title = format!("Show {hidden} older {noun} in full-screen viewer");
    (more.0.with_tooltip(title), more.1)
}

fn pills_of_decision_stage(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    excluded: Option<&str>,
    older_pinned: bool,
) -> Option<Element> {
    let state = ctx.state;
    let shown = state.card_artifacts(&decision.task_id, Some(&decision.id))?;
    let artifacts = shown
        .ids
        .iter()
        .filter(|id| excluded != Some(id.as_str()))
        .filter_map(|id| state.artifact_by_id(id))
        .collect();
    let explainers = &state.features.cards.explainers_by_decision;
    build_artifact_stage(
        ctx,
        ArtifactStage {
            artifacts,
            explainer: explainers.get(&decision.id),
            explain: Some(ArtifactStageAction::RetryPlanExplainer(decision.id.clone()).into()),
            hidden: if older_pinned { 0 } else { shown.hidden },
            open_all: shown
                .latest
                .clone()
                .map(|id| InspectorAction::OpenAllArtifacts(id).into()),
            ..ArtifactStage::default()
        },
    )
}

pub fn build_artifact_stage(ctx: &RenderCtx<'_>, stage: ArtifactStage<'_>) -> Option<Element> {
    let mut pills: Vec<(Element, f32)> = Vec::new();
    let has_video = stage.artifacts.iter().any(|artifact| {
        artifact.kind == "video"
            || matches!(
                artifact.metadata["ref"].as_str(),
                Some("plan-explainer" | "research-explainer")
            )
    });
    if let Some(leading) = stage.leading {
        pills.push((leading, 140.0));
    }
    for artifact in &stage.artifacts {
        pills.push(artifact_pill(ctx, artifact));
    }
    if !has_video {
        pills.extend(explainer_pill(
            ctx,
            stage.explainer,
            stage.explain,
            stage.can_generate,
        ));
    }
    if let Some(diff) = stage.diff {
        pills.extend(diff_pills(ctx, &diff));
    }
    if let Some(open_all) = stage.open_all.filter(|_| stage.hidden > 0) {
        pills.push(older_button(ctx, stage.hidden, open_all));
    }
    let thumbs = super::review_thumbnail_strip(ctx, &stage.artifacts);
    let mut failure_blocks: Vec<Element> = Vec::new();
    for artifact in &stage.artifacts {
        if artifact.kind == "test_results" {
            if let Some(parsed) = ctx.state.parsed_test_results(artifact) {
                if let Some(block) = test_results_failing_preview(ctx, artifact, &parsed, false) {
                    failure_blocks.push(block);
                }
            }
        }
    }
    if pills.is_empty() && thumbs.is_none() && failure_blocks.is_empty() {
        return None;
    }
    let max_width = super::deck::deck_card_inner_width(ctx, false, false).max(240.0);
    let wrapped = (!pills.is_empty()).then(|| wrap(pills, max_width));
    if thumbs.is_none() && failure_blocks.is_empty() {
        return wrapped;
    }
    let mut col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    if let Some(thumbs) = thumbs {
        col = col.child(thumbs);
    }
    if let Some(wrapped) = wrapped {
        col = col.child(wrapped);
    }
    for block in failure_blocks {
        col = col.child(block);
    }
    Some(col)
}

fn wrap(pills: Vec<(Element, f32)>, max_width: f32) -> Element {
    let line = || {
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
    };
    let mut column = Element::column(Role::Region)
        .with_test_id("artifact-pills")
        .with_label("Open card artifacts full-screen")
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    let mut row = line();
    let mut used = 0.0;
    for (element, width) in pills {
        if used > 0.0 && used + width > max_width {
            column = column.child(std::mem::replace(&mut row, line()));
            used = 0.0;
        }
        used += width + 6.0;
        row = row.child(element);
    }
    column.child(row)
}

fn stage_pill_shell(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    accessible: &str,
    action: UiAction,
    accent: bool,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let border = if focused {
        tokens.focus_ring
    } else if accent {
        if hovered {
            tokens.accent_color
        } else {
            tokens.accent_border
        }
    } else if hovered {
        tokens.accent_border
    } else {
        tokens.border_subtle
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(accessible)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(9.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(6.0)
}

fn more_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    action: UiAction,
) -> (Element, f32) {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_medium
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered || focused {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 4.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(6.0)
        .child(label(text, 11.0, FontWeight::Medium, fg));
    let width =
        super::head::measure_head_text(text, FontKind::Sans.normal(), 11.0, FontWeight::Medium)
            + 18.0;
    (el, width)
}

fn pill(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    icon: Option<IconKind>,
    action: UiAction,
) -> (Element, f32) {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let fg = if hovered {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let mut el = stage_pill_shell(ctx, test_id, text, action, false);
    if let Some(icon) = icon {
        el = el.child(Element::icon(icon, tokens.text_secondary, 12.0));
    }
    el = el
        .child(label(text, 11.5, FontWeight::Medium, fg))
        .child(Element::icon(
            IconKind::ArrowUpRight,
            if hovered {
                tokens.accent_text
            } else {
                tokens.text_muted.with_alpha(0.8)
            },
            11.0,
        ));
    let width = 7.0 * text.chars().count() as f32 + if icon.is_some() { 52.0 } else { 36.0 };
    (el, width)
}

fn artifact_pill(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> (Element, f32) {
    let tokens = ctx.tokens;
    let icon = artifact_display_icon(artifact);
    let title = match artifact.title.char_indices().nth(TITLE_CHARS) {
        Some((end, _)) => format!("{}…", &artifact.title[..end]),
        None => artifact.title.clone(),
    };
    let script_ok = ctx.state.script_exit_code(&artifact.id) == Some(0);
    let test_id = format!("artifact-pill-{}", artifact.id);
    let hovered = ctx.is_hovered(&test_id);
    if artifact.kind == "test_results" {
        return test_results_artifact_pill(ctx, artifact, &test_id, &title, hovered);
    }
    if script_ok {
        let (ok_bg, ok_border, ok_fg) = Tone::Success.colors(tokens);
        let button = stage_pill_shell(
            ctx,
            &test_id,
            &artifact.title,
            InspectorAction::ShowArtifact(artifact.id.clone()).into(),
            false,
        )
        .with_background(if hovered {
            ok_bg.with_alpha(0.24)
        } else {
            ok_bg
        })
        .with_border(Border::new(1.0, ok_border))
        .child(Element::icon(icon, ok_fg, 12.0))
        .child(label(&title, 11.5, FontWeight::Medium, ok_fg))
        .child(
            Element::row(Role::Region)
                .with_label("Exited 0")
                .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
                .child(Element::icon(IconKind::Check, ok_fg, 10.0)),
        )
        .child(Element::icon(
            IconKind::ArrowUpRight,
            if hovered { ok_fg } else { ok_fg.with_alpha(0.7) },
            11.0,
        ))
        .with_tooltip(format!("Script exited 0 — click to inspect {}", artifact.title));
        let width = 7.0 * title.chars().count() as f32 + 66.0;
        return (button, width);
    }
    let kind = artifact_kind_label(&artifact.kind).to_lowercase();
    let (button, width) = pill(
        ctx,
        &test_id,
        &title,
        Some(icon),
        InspectorAction::ShowArtifact(artifact.id.clone()).into(),
    );
    let button = button
        .with_label(artifact.title.clone())
        .with_tooltip(format!("Open {kind} full-screen: {}", artifact.title));
    (button, width)
}

pub(crate) fn test_results_badge_style(
    outcome: TestOutcome,
) -> (IconKind, Option<Tone>) {
    match outcome {
        TestOutcome::Passed => (IconKind::Check, Some(Tone::Success)),
        TestOutcome::Failed => (IconKind::X, Some(Tone::Danger)),
        TestOutcome::Skipped => (IconKind::Minus, Some(Tone::Warning)),
        TestOutcome::Empty | TestOutcome::Unparsed => (IconKind::CheckCircle2, None),
    }
}

fn test_results_artifact_pill(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    test_id: &str,
    title: &str,
    hovered: bool,
) -> (Element, f32) {
    let tokens = ctx.tokens;
    let parsed = ctx.state.parsed_test_results(artifact);
    let (summary, icon, tone) = match parsed.as_deref() {
        Some(parsed) => {
            let (icon, tone) = test_results_badge_style(parsed.outcome);
            (parsed.pill_summary(), icon, tone)
        }
        None => (title.to_string(), IconKind::CheckCircle2, None),
    };
    let show_title = parsed.is_some() && !title.is_empty();
    let accessible = if show_title {
        format!("{}: {summary}", artifact.title)
    } else {
        summary.clone()
    };
    let mut button = stage_pill_shell(
        ctx,
        test_id,
        &accessible,
        InspectorAction::ShowArtifact(artifact.id.clone()).into(),
        false,
    );
    let (icon_color, summary_color, arrow_color) = match tone {
        Some(tone) => {
            let (bg, border, fg) = tone.colors(tokens);
            button = button
                .with_background(if hovered { bg.with_alpha(0.24) } else { bg })
                .with_border(Border::new(1.0, border));
            (fg, fg, if hovered { fg } else { fg.with_alpha(0.75) })
        }
        None => (
            tokens.text_muted,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            if hovered {
                tokens.accent_text
            } else {
                tokens.text_muted.with_alpha(0.8)
            },
        ),
    };
    button = button.child(Element::icon(icon, icon_color, 12.0));
    if show_title {
        let short_title = match title.char_indices().nth(24) {
            Some((end, _)) => format!("{}…", &title[..end]),
            None => title.to_string(),
        };
        button = button
            .child(label(
                short_title,
                11.5,
                FontWeight::Medium,
                if tone.is_some() {
                    summary_color
                } else if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
            ))
            .child(label(
                "·",
                11.0,
                FontWeight::Regular,
                summary_color.with_alpha(0.65),
            ));
    }
    button = button
        .child(Element::text(
            summary.clone(),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: summary_color,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(Element::icon(IconKind::ArrowUpRight, arrow_color, 11.0))
        .with_tooltip(format!("{} — {summary} (click to inspect)", artifact.title));
    let char_count = summary.chars().count() + if show_title { title.chars().count() + 2 } else { 0 };
    let width = 7.0 * char_count as f32 + 54.0;
    (button, width)
}

pub(crate) fn test_results_failing_preview(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    parsed: &ParsedTestResults,
    compact: bool,
) -> Option<Element> {
    let (names, more) = parsed.failing_preview(3);
    if names.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let id = format!("test-results-failures-{}", artifact.id);
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let pad = if compact {
        Edges::new(2.0, 6.0, 4.0, 22.0)
    } else {
        Edges::new(4.0, 8.0, 4.0, 8.0)
    };
    let mut col = Element::column(Role::Button)
        .with_test_id(&id)
        .with_label(format!(
            "Failing tests in {}: {}",
            artifact.title,
            names.join(", ")
        ))
        .with_tooltip(format!("Open test results: {}", artifact.title))
        .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_radius(6.0)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(pad)
                .gap(2.0)
                .shrink(0.0)
                .clip(),
        );
    if hovered {
        col = col.with_background(tokens.bg_surface_hover);
    }
    if focused {
        col = col.with_border(Border::new(1.0, tokens.focus_ring));
    }
    for name in names {
        col = col.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(5.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::X, tokens.danger, 10.0))
                .child(
                    Element::text(
                        name,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.0,
                            weight: FontWeight::Regular,
                            line_height: 1.35,
                            color: if hovered {
                                tokens.text_strong
                            } else {
                                tokens.text_secondary
                            },
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .ellipsis(),
                ),
        );
    }
    if more > 0 {
        col = col.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(1.0, 0.0, 0.0, 15.0))
                        .shrink(0.0),
                )
                .child(label(
                    format!("+{more} more"),
                    10.5,
                    FontWeight::Medium,
                    tokens.text_muted,
                )),
        );
    }
    Some(col)
}

fn explainer_pill(
    ctx: &RenderCtx<'_>,
    status: Option<&ExplainerStatus>,
    explain: Option<UiAction>,
    can_generate: bool,
) -> Option<(Element, f32)> {
    let tokens = ctx.tokens;
    let waiting = |test_id: &str, icon: IconKind, text: &str, status: &ExplainerStatus, fallback: &str| {
        let title = status.reason.clone().unwrap_or_else(|| fallback.to_string());
        let element = Element::row(Role::Status)
            .with_test_id(test_id)
            .with_label(text)
            .with_tooltip(title)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(9.0, 4.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(6.0)
            .child(Element::icon(icon, tokens.text_muted, 12.0))
            .child(label(text, 11.5, FontWeight::Medium, tokens.text_muted));
        (element, 7.0 * text.chars().count() as f32 + 36.0)
    };
    match status.map(|status| (status.status.as_str(), status)) {
        Some(("queued", status)) => Some(waiting(
            "explainer-queued",
            IconKind::Film,
            "Explainer queued",
            status,
            "Waiting for GPU/CPU capacity",
        )),
        Some(("generating", status)) => Some(waiting(
            "explainer-generating",
            IconKind::Loader2,
            "Generating explainer…",
            status,
            "Rendering plan explainer video",
        )),
        Some(("failed", status)) => {
            let hovered = ctx.is_hovered("explainer-retry");
            let button = stage_pill_shell(ctx, "explainer-retry", "Retry explainer", explain?, false)
                .child(Element::icon(IconKind::RotateCcw, tokens.text_secondary, 12.0))
                .child(label(
                    "Retry explainer",
                    11.5,
                    FontWeight::Medium,
                    if hovered {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                ));
            let title = status.reason.clone().unwrap_or_else(|| {
                "Explainer generation failed — click to retry".to_string()
            });
            Some((button.with_tooltip(title), 130.0))
        }
        _ if can_generate => {
            let tokens = ctx.tokens;
            let hovered = ctx.is_hovered("explainer-generate");
            let button = stage_pill_shell(
                ctx,
                "explainer-generate",
                "Generate video",
                explain?,
                false,
            )
            .child(Element::icon(IconKind::Film, tokens.text_secondary, 13.0))
            .child(label(
                "Generate video",
                11.5,
                FontWeight::Medium,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
            ))
            .with_tooltip("Generate a narrated visual showcase video");
            Some((button, 130.0))
        }
        _ => None,
    }
}

fn diff_pills(ctx: &RenderCtx<'_>, diff: &DiffPills<'_>) -> Vec<(Element, f32)> {
    let tokens = ctx.tokens;
    let open = |tab: InspectorTab| UiAction::OpenInspector {
        task_id: diff.task_id.to_string(),
        tab,
    };
    let changes_label = diff.stats.map_or_else(
        || "Diff".to_string(),
        |stats| format!("Diff +{} -{}", stats.additions, stats.deletions),
    );
    let diff_hovered = ctx.is_hovered("stage-diff");
    let mut changes = stage_pill_shell(
        ctx,
        "stage-diff",
        &changes_label,
        open(InspectorTab::Diff),
        false,
    )
    .child(Element::icon(IconKind::GitCompare, tokens.text_secondary, 12.0))
    .child(label(
        "Diff",
        11.5,
        FontWeight::Medium,
        if diff_hovered {
            tokens.text_strong
        } else {
            tokens.text_primary
        },
    ));
    if let Some(stats) = diff.stats {
        changes = changes
            .child(Element::text(
                format!("+{}", stats.additions),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.success,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(Element::text(
                format!("-{}", stats.deletions),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.danger,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
    }
    changes = changes.child(Element::icon(
        IconKind::ArrowUpRight,
        if diff_hovered {
            tokens.text_primary
        } else {
            tokens.text_muted.with_alpha(0.6)
        },
        11.0,
    ));
    let changes_width = 7.0 * changes_label.chars().count() as f32 + 52.0;
    let (impact, impact_width) = pill(
        ctx,
        "stage-impact",
        "Impact",
        Some(IconKind::Share),
        open(InspectorTab::Impact),
    );
    let guide_text = match diff.guide_count {
        Some(count) => format!("Review guide {count}"),
        None => "Review guide".to_string(),
    };
    let recommended = should_recommend_review_guide(diff.stats);
    let guide_hovered = ctx.is_hovered("stage-review-guide");
    let mut guide = stage_pill_shell(
        ctx,
        "stage-review-guide",
        &guide_text,
        open(InspectorTab::ReviewGuide),
        recommended,
    );
    if recommended {
        guide = guide.with_background(if guide_hovered {
            tokens.accent_soft.with_alpha(0.24)
        } else {
            tokens.accent_soft
        });
    }
    let guide_fg = if recommended {
        tokens.accent_text
    } else if guide_hovered {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    guide = guide
        .child(Element::icon(
            IconKind::ListChecks,
            if recommended {
                tokens.accent_text
            } else {
                tokens.text_secondary
            },
            12.0,
        ))
        .child(label("Review guide", 11.5, FontWeight::Medium, guide_fg));
    if let Some(count) = diff.guide_count {
        guide = guide.child(Element::text(
            count.to_string(),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    guide = guide.child(Element::icon(
        IconKind::ArrowUpRight,
        if guide_hovered {
            tokens.text_primary
        } else {
            tokens.text_muted.with_alpha(0.6)
        },
        11.0,
    ));
    let guide_width = 7.0 * guide_text.chars().count() as f32 + 52.0;
    let hint = review_guide_tooltip(diff.stats);
    let title = hint.map_or_else(
        || "Open Review guide full-screen".to_string(),
        |hint| format!("{hint} — open full-screen"),
    );
    vec![
        (changes.with_tooltip("Open Diff full-screen"), changes_width),
        (
            impact.with_tooltip("Open Change Impact graph full-screen"),
            impact_width,
        ),
        (guide.with_tooltip(title), guide_width),
    ]
}
