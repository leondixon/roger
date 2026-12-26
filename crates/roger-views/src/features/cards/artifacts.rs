use crate::features::widgets::small_button;
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactStageAction, Edges, IconKind, InspectorAction, InspectorTab, Role, UiAction,
};
use roger_kit::{badge, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchDecision};
use roger_state::features::cards::ExplainerStatus;
use roger_state::logic::review::review_card::{
    review_guide_tooltip, should_recommend_review_guide, DiffSizeStats,
};
use roger_state::logic::threads::design_canvas::artifact_kind_label;

const LINE_WIDTH: f32 = 600.0;
const TITLE_CHARS: usize = 28;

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

pub fn build_research_artifact_stage(ctx: &RenderCtx<'_>, task_id: &str) -> Option<Element> {
    let state = ctx.state;
    let shown = state.card_artifacts(task_id, None)?;
    let artifacts = shown
        .ids
        .iter()
        .filter_map(|id| state.artifact_by_id(id))
        .collect();
    let explainer = state.features.cards.explainers_by_task.get(task_id);
    let generate = ArtifactStageAction::GenerateExplainer(task_id.to_string());
    let stage = build_artifact_stage(
        ctx,
        ArtifactStage {
            artifacts,
            explainer,
            explain: Some(generate.into()),
            can_generate: explainer.is_none_or(|status| status.status == "ready"),
            hidden: shown.hidden,
            open_all: shown
                .latest
                .clone()
                .map(|id| InspectorAction::ShowArtifact(id).into()),
            ..ArtifactStage::default()
        },
    )?;
    Some(padded(stage))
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

pub fn build_plan_artifact_stage(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    task_id: &str,
    on_document_step: bool,
) -> Option<Element> {
    let spec = ctx.state.plan_artifact(&decision.id, task_id);
    let document = spec.filter(|spec| ctx.state.artifact_text(&spec.id).is_some());
    match document {
        Some(_) if !on_document_step => None,
        _ => pills_of_decision(ctx, decision, document.map(|spec| spec.id.as_str())),
    }
}

pub fn build_decision_artifact_stage(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
) -> Option<Element> {
    pills_of_decision(ctx, decision, None)
}

fn pills_of_decision(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    excluded: Option<&str>,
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
    let stage = build_artifact_stage(
        ctx,
        ArtifactStage {
            artifacts,
            explainer: explainers.get(&decision.id),
            explain: Some(ArtifactStageAction::RetryPlanExplainer(decision.id.clone()).into()),
            hidden: shown.hidden,
            open_all: shown
                .latest
                .clone()
                .map(|id| InspectorAction::ShowArtifact(id).into()),
            ..ArtifactStage::default()
        },
    )?;
    Some(padded(stage))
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
        let hidden = stage.hidden;
        let noun = if hidden == 1 { "artifact" } else { "artifacts" };
        let more = pill(
            ctx,
            "stage-more",
            &format!("+{hidden} older"),
            None,
            open_all,
        );
        let title = format!("Show {hidden} older {noun} in full-screen viewer");
        pills.push((more.0.with_tooltip(title), more.1));
    }
    if pills.is_empty() {
        return None;
    }
    Some(wrap(pills))
}

fn wrap(pills: Vec<(Element, f32)>) -> Element {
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
        if used > 0.0 && used + width > LINE_WIDTH {
            column = column.child(std::mem::replace(&mut row, line()));
            used = 0.0;
        }
        used += width + 6.0;
        row = row.child(element);
    }
    column.child(row)
}

fn pill(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    icon: Option<IconKind>,
    action: UiAction,
) -> (Element, f32) {
    let width = 7.0 * text.chars().count() as f32 + if icon.is_some() { 44.0 } else { 26.0 };
    let button = small_button(ctx, test_id, text, ButtonVariant::Secondary, icon, action);
    (button, width)
}

fn artifact_pill(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> (Element, f32) {
    let icon = match artifact.kind.as_str() {
        "video" => IconKind::Play,
        "script" => IconKind::Terminal,
        "diff" => IconKind::GitCompare,
        "review_guide" => IconKind::ListChecks,
        _ => IconKind::FileText,
    };
    let title = match artifact.title.char_indices().nth(TITLE_CHARS) {
        Some((end, _)) => format!("{}…", &artifact.title[..end]),
        None => artifact.title.clone(),
    };
    let kind = artifact_kind_label(&artifact.kind).to_lowercase();
    let (button, width) = pill(
        ctx,
        &format!("artifact-pill-{}", artifact.id),
        &title,
        Some(icon),
        InspectorAction::ShowArtifact(artifact.id.clone()).into(),
    );
    let button = button
        .with_label(artifact.title.clone())
        .with_tooltip(format!("Open {kind} full-screen: {}", artifact.title));
    (button, width)
}

fn explainer_pill(
    ctx: &RenderCtx<'_>,
    status: Option<&ExplainerStatus>,
    explain: Option<UiAction>,
    can_generate: bool,
) -> Option<(Element, f32)> {
    let waiting = |test_id: &str, text: &str, status: &ExplainerStatus, fallback: &str| {
        let title = status.reason.clone().unwrap_or_else(|| fallback.to_string());
        let element = badge(text, Tone::Muted, ctx.tokens)
            .with_test_id(test_id)
            .with_label(text)
            .with_tooltip(title);
        (element, 7.0 * text.chars().count() as f32 + 20.0)
    };
    match status.map(|status| (status.status.as_str(), status)) {
        Some(("queued", status)) => Some(waiting(
            "explainer-queued",
            "Explainer queued",
            status,
            "Waiting for GPU/CPU capacity",
        )),
        Some(("generating", status)) => Some(waiting(
            "explainer-generating",
            "Generating explainer…",
            status,
            "Rendering plan explainer video",
        )),
        Some(("failed", status)) => {
            let (button, width) = pill(
                ctx,
                "explainer-retry",
                "Retry explainer",
                Some(IconKind::RotateCcw),
                explain?,
            );
            let title = status.reason.clone().unwrap_or_else(|| {
                "Explainer generation failed — click to retry".to_string()
            });
            Some((button.with_tooltip(title), width))
        }
        _ if can_generate => {
            let (button, width) = pill(
                ctx,
                "explainer-generate",
                "Generate video",
                Some(IconKind::Play),
                explain?,
            );
            let title = "Generate a narrated visual showcase video";
            Some((button.with_tooltip(title), width))
        }
        _ => None,
    }
}

fn diff_pills(ctx: &RenderCtx<'_>, diff: &DiffPills<'_>) -> Vec<(Element, f32)> {
    let open = |tab: InspectorTab| UiAction::OpenInspector {
        task_id: diff.task_id.to_string(),
        tab,
    };
    let changes = diff.stats.map_or_else(
        || "Diff".to_string(),
        |stats| format!("Diff +{} -{}", stats.additions, stats.deletions),
    );
    let (changes, changes_width) = pill(
        ctx,
        "stage-diff",
        &changes,
        Some(IconKind::GitCompare),
        open(InspectorTab::Diff),
    );
    let (impact, impact_width) = pill(
        ctx,
        "stage-impact",
        "Impact",
        Some(IconKind::Share),
        open(InspectorTab::Impact),
    );
    let guide = match diff.guide_count {
        Some(count) => format!("Review guide {count}"),
        None => "Review guide".to_string(),
    };
    let (mut guide, guide_width) = pill(
        ctx,
        "stage-review-guide",
        &guide,
        Some(IconKind::ListChecks),
        open(InspectorTab::ReviewGuide),
    );
    let hint = review_guide_tooltip(diff.stats);
    if should_recommend_review_guide(diff.stats) {
        guide = guide.with_border(roger_core::Border::new(1.0, ctx.tokens.accent_border));
    }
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
