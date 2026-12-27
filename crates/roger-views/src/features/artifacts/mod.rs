pub mod attachments;
pub mod chat;
pub mod comments;
pub mod design;
pub mod diagram;
pub mod document;
pub mod editing;
pub mod export;
pub mod files;
pub mod image_compare;
pub mod json_viewer;
pub mod lines;
pub mod media;
pub mod revisions;
pub mod selection;
pub mod script;
pub mod table_viewer;

use crate::features::inspector::header::{compact_badge, pill_chip};
use crate::features::widgets::{empty_state, icon_button, loading, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, Color, CursorKind, DocumentsAction, Edges, FontWeight, IconKind,
    InspectorAction, MdEvent, NativeAction, Role, UiAction,
};
use roger_kit::{label, rich::MarkdownView, virtual_list, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{ArtifactCommand, OrchArtifact, OrchTask};
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};
use roger_state::logic::threads::artifacts::{group_artifact_versions, ArtifactVersionGroup};
use roger_state::logic::threads::design_canvas::{artifact_kind_label, is_design_kind};
use roger_state::logic::threads::shell_script::is_shell_script_artifact;
use roger_state::logic::threads::video::is_video_artifact;

const RAIL_WIDTH: f32 = 284.0;
const RAIL_LIST: &str = "artifact-rail-list";

fn is_versioned_artifact(artifact: &OrchArtifact) -> bool {
    !matches!(artifact.kind.as_str(), "image" | "url") && !is_video_artifact(artifact)
}

fn kind_tone(kind: &str) -> Tone {
    match kind {
        "design" | "mockup" | "mermaid" => Tone::Accent,
        "image" | "video" | "script" => Tone::Success,
        "diff" | "review_guide" => Tone::Warning,
        "spec" | "url" => Tone::Neutral,
        _ => Tone::Muted,
    }
}

fn kind_icon(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> IconKind {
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
    } else {
        IconKind::FileText
    }
}

pub fn header_actions(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let Some(artifact) = ctx.state.effective_artifact(&task.id) else {
        return Vec::new();
    };
    let tokens = ctx.tokens;
    let mut actions = Vec::new();
    let versioned = is_versioned_artifact(artifact);
    if !versioned {
        if artifact.kind == "url" {
            let link_text = artifact
                .path
                .as_deref()
                .or(artifact.content.as_deref())
                .unwrap_or("")
                .to_string();
            actions.push(
                small_button(
                    ctx,
                    "artifact-copy-link",
                    "Copy",
                    ButtonVariant::Ghost,
                    Some(IconKind::Copy),
                    UiAction::Native(NativeAction::CopyText(link_text)),
                )
                .with_label("Copy link")
                .with_tooltip("Copy link"),
            );
        } else if let Some(path) = artifact.path.as_deref() {
            actions.push(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().max_w(220.0).clip())
                    .with_test_id("artifact-path")
                    .with_tooltip(path.to_string())
                    .child(
                        roger_kit::mono_line(path, tokens.size_2xs, tokens.text_muted).ellipsis(),
                    ),
            );
        }
    }
    actions.extend(script::header_actions(ctx, task, artifact));
    if versioned {
        actions.push(revisions::trigger(ctx, artifact));
    }
    actions.extend(document::header_actions(ctx, task, artifact));
    actions
}

pub fn rail_toggle(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let artifacts = ctx.state.artifacts_for_task(&task.id);
    if artifacts.is_empty() {
        return None;
    }
    let count = group_artifact_versions(artifacts).len();
    let open = ctx.state.features.artifacts.rail;
    Some(
        pill_chip(
            ctx,
            "inspector-all-artifacts",
            format!("All artifacts ({count})"),
            Some(IconKind::Layers),
            open,
            true,
            ArtifactsAction::SetRail(!open).into(),
        )
        .with_checked(Some(open))
        .with_tooltip(if open {
            "Hide all artifacts list"
        } else {
            "Browse all artifacts produced by this thread"
        }),
    )
}

pub fn rail(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    if !ctx.state.features.artifacts.rail {
        return None;
    }
    let groups = group_artifact_versions(ctx.state.artifacts_for_task(&task.id));
    if groups.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let selected = ctx
        .state
        .effective_artifact(&task.id)
        .map(|artifact| artifact.id.as_str());
    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(39.0)
                .shrink(0.0)
                .padding(Edges::new(10.0, 10.0, 10.0, 12.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .child(label(
            "All artifacts",
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(compact_badge(groups.len().to_string(), Tone::Neutral, tokens))
        .child(roger_kit::spacer())
        .child(icon_button(
            ctx,
            "artifact-rail-close",
            "Collapse all artifacts list",
            IconKind::PanelLeftClose,
            ArtifactsAction::SetRail(false).into(),
        ));
    let mut list = virtual_list(ctx.ui, RAIL_LIST, groups.len(), 62.0, tokens, |index| {
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::new(0.0, 0.0, 4.0, 0.0)),
            )
            .child(rail_item(ctx, &groups[index], index, selected))
    });
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::all(8.0);
    let inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .child(head)
        .child(roger_kit::divider(tokens))
        .child(
            list.with_label("Artifacts produced by this thread")
                .arrow_navigation(false),
        );
    let border = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);
    Some(
        Element::row(Role::Region)
            .with_test_id("artifact-rail")
            .with_label("All thread artifacts")
            .with_style(
                LayoutStyle::row()
                    .w(RAIL_WIDTH)
                    .h_full()
                    .shrink(0.0)
                    .clip(),
            )
            .with_background(tokens.bg_sidebar)
            .child(inner)
            .child(border),
    )
}

fn rail_item(
    ctx: &RenderCtx<'_>,
    group: &ArtifactVersionGroup<'_>,
    index: usize,
    selected: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    let artifact = group.latest;
    let active = group
        .versions
        .iter()
        .any(|version| Some(version.id.as_str()) == selected);
    let id = format!("artifact-rail-{}", artifact.id);
    let hovered = ctx.is_hovered(&id);
    let mut meta = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(0.0, 0.0, 0.0, 19.0))
                .gap(5.0)
                .align(Align::Center),
        )
        .child(compact_badge(
            artifact_kind_label(&artifact.kind),
            kind_tone(&artifact.kind),
            tokens,
        ));
    if index == 0 {
        meta = meta.child(compact_badge("Latest", Tone::Muted, tokens));
    }
    if group.versions.len() > 1 {
        meta = meta.child(compact_badge(
            format!("{} versions", group.versions.len()),
            Tone::Muted,
            tokens,
        ));
    }
    if artifact.decision_id.is_some() {
        meta = meta.child(compact_badge("Decision", Tone::Warning, tokens));
    }
    let age = format_relative_time(
        &artifact.created_at,
        ctx.state.now_ms,
        ctx.state.utc_offset_minutes,
    );
    if !age.is_empty() {
        meta = meta.child(roger_kit::spacer()).child(
            text_line(age, tokens.size_2xs, tokens.text_muted).with_tooltip(format_full_timestamp(
                &artifact.created_at,
                ctx.state.utc_offset_minutes,
            )),
        );
    }
    let background = if active {
        tokens.accent_soft
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let border = if active {
        tokens.accent_border
    } else if ctx.is_focused(&id) {
        tokens.focus_ring
    } else if hovered {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    let tooltip = match &artifact.path {
        Some(path) => format!("{} — {path}", artifact.title),
        None => artifact.title.clone(),
    };
    let icon_color = if active {
        tokens.accent_text
    } else {
        tokens.text_muted
    };
    let top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(7.0).align(Align::Center))
        .child(Element::icon(kind_icon(ctx, artifact), icon_color, 12.0))
        .child(
            label(
                &artifact.title,
                tokens.size_xs,
                FontWeight::Medium,
                tokens.text_strong,
            )
            .ellipsis(),
        );
    Element::column(Role::ListItem)
        .with_test_id(id)
        .with_label(artifact.title.clone())
        .with_tooltip(tooltip)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 8.0))
                .gap(6.0)
                .clip(),
        )
        .with_background(background)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .with_selected(active)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
        .child(top)
        .child(meta)
}

pub fn side_chat_pane(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let artifact = ctx.state.effective_artifact(&task.id)?;
    let shown = ctx.state.shown_side_chat(&artifact.id)?;
    Some(chat::pane(ctx, task, artifact, shown))
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let body = Element::column(Role::TabPanel)
        .with_test_id("inspector-artifact-body")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .clip(),
        );
    let Some(artifact) = ctx.state.effective_artifact(&task.id) else {
        return body.with_label("Artifacts").child(empty_state(
            ctx,
            "artifact-none",
            "Select an artifact or view tab above.",
            "",
            Vec::new(),
        ));
    };
    let content = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .clip(),
        )
        .children(version_tabs(ctx, task, artifact))
        .child(by_kind(ctx, task, artifact));
    let row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .align(Align::Stretch),
        )
        .child(content)
        .children(document::comments_panel(ctx, artifact));
    body.with_label(artifact.title.clone())
        .child(row)
        .children(revisions::history(ctx, artifact))
}

fn by_kind(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    if is_video_artifact(artifact) {
        media::video(ctx, artifact)
    } else if artifact.kind == "image" {
        let groups = group_artifact_versions(ctx.state.artifacts_for_task(&task.id));
        let group = groups
            .iter()
            .find(|group| group.versions.iter().any(|v| v.id == artifact.id));
        let has_version_tabs = group.is_some_and(|g| g.versions.len() >= 2);
        let compared = group.and_then(|g| image_compare::active_compare(ctx, &g.versions));
        match compared {
            Some((before, after, v_before, v_after, state)) => {
                image_compare::build(ctx, before, after, v_before, v_after, state)
            }
            None => media::image(ctx, task, artifact, has_version_tabs),
        }
    } else if artifact.kind == "url" {
        media::link(ctx, task, artifact)
    } else if is_design_kind(&artifact.kind) {
        design::build(ctx, artifact)
    } else if is_shell_script_artifact(artifact, ctx.state.artifact_text(&artifact.id)) {
        script::build(ctx, task, artifact)
    } else {
        document::build(ctx, task, artifact)
    }
}

fn version_tabs(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
) -> Option<Element> {
    let groups = group_artifact_versions(ctx.state.artifacts_for_task(&task.id));
    let group = groups
        .iter()
        .find(|group| group.versions.iter().any(|v| v.id == artifact.id))?;
    if group.versions.len() < 2 {
        return None;
    }
    let mut row = Element::row(Role::TabList)
        .with_test_id("artifact-version-tabs")
        .with_label("Artifact versions")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .shrink(0.0)
                .px(12.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        )
        .arrow_navigation(true);
    for (index, version) in group.versions.iter().enumerate() {
        let selected = version.id == artifact.id;
        row = row.child(
            small_button(
                ctx,
                &format!("artifact-version-{}", version.id),
                format!("v{}", index + 1),
                if selected {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                },
                None,
                InspectorAction::ShowArtifact(version.id.clone()).into(),
            )
            .with_role(Role::Tab)
            .with_selected(selected)
            .with_tooltip(format_full_timestamp(
                &version.created_at,
                ctx.state.utc_offset_minutes,
            )),
        );
    }
    if let Some(compare_btn) = image_compare::trigger_button(ctx, &group.versions, artifact) {
        row = row.child(roger_kit::spacer()).child(compare_btn);
    }
    Some(row)
}

pub fn text<'a>(ctx: &RenderCtx<'a>, artifact: &'a OrchArtifact) -> Result<&'a str, Box<Element>> {
    if let Some(draft) = ctx.state.side_chat_draft(&artifact.id) {
        return Ok(draft);
    }
    if let Some(text) = ctx.state.artifact_text(&artifact.id) {
        return Ok(text);
    }
    let command = ArtifactCommand::Content {
        artifact_id: artifact.id.clone(),
    };
    Err(Box::new(
        if ctx.state.features.artifacts.contents.contains_key(&artifact.id) {
            empty_state(
                ctx,
                "artifact-no-preview",
                "This file cannot be previewed inline.",
                "",
                Vec::new(),
            )
        } else if artifact.path.is_none() {
            empty_state(
                ctx,
                "artifact-no-content",
                "This artifact has no inline content or file path.",
                "",
                Vec::new(),
            )
        } else if let Some(error) = ctx.state.load_error(command) {
            empty_state(
                ctx,
                "artifact-error",
                "Couldn't load the artifact",
                error,
                vec![small_button(
                    ctx,
                    "artifact-retry",
                    "Retry",
                    ButtonVariant::Secondary,
                    None,
                    ArtifactsAction::Open(artifact.id.clone()).into(),
                )],
            )
        } else {
            loading(ctx, "artifact-loading", "Loading artifact")
        },
    ))
}

pub fn markdown(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    key: String,
    source: &str,
) -> Element {
    let view = ctx.state.features.documents.view(&key);
    let events = |event: MdEvent| {
        Some(
            DocumentsAction::Event {
                document: key.clone(),
                task_id: Some(task.id.clone()),
                event,
            }
            .into(),
        )
    };
    let markdown = MarkdownView {
        events: Some(&events),
        state: Some(&view),
        size: ctx.tokens.size_md,
        ..MarkdownView::new(&key)
    };
    let mut root = markdown.view(source, ctx.tokens);
    normalize_markdown_tables(&mut root);
    root
}

fn normalize_markdown_tables(el: &mut Element) {
    if el.style.grid_columns > 0 {
        for cell in &mut el.children {
            cell.style.padding = Edges::new(5.0, 8.0, 6.0, 8.0);
            normalize_table_text(cell);
        }
        return;
    }
    for child in &mut el.children {
        normalize_markdown_tables(child);
    }
}

fn normalize_table_text(el: &mut Element) {
    if let roger_layout::ElementKind::RichText { text, .. } = &mut el.kind {
        let rich = std::sync::Arc::make_mut(text);
        rich.size = 12.5;
        rich.line_height = 1.62;
        for span in &mut rich.spans {
            span.size = 12.5;
        }
    }
    for child in &mut el.children {
        normalize_table_text(child);
    }
}
