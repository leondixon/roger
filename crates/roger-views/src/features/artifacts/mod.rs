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
pub mod test_results;

use crate::features::inspector::header::{pill_chip, xs_icon_button};
use crate::features::widgets::{empty_state, loading, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, Color, CornerRadii, CursorKind, DocumentsAction, Edges,
    FeatureAction, FontKind, FontWeight, IconKind, InspectorAction, MdEvent, NativeAction,
    ResolvedTokens, RichText, Role, TextAlign, TextMeasurer, TextSpan, TextStyle, ThemeMode,
    UiAction,
};
use roger_kit::{
    label, rich::MarkdownView, virtual_list, virtual_list_around, wrapping_row, ButtonVariant, Tone,
};
use roger_layout::{Align, Dim, Element, ElementKind, LayoutStyle};
use roger_protocol::{ArtifactCommand, OrchArtifact, OrchTask};
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};
use roger_state::logic::threads::artifacts::{group_artifact_versions, ArtifactVersionGroup};
use roger_state::logic::threads::design_canvas::{artifact_kind_label, is_design_kind};
use roger_state::logic::threads::shell_script::is_shell_script_artifact;
use roger_state::logic::threads::video::is_video_artifact;
use roger_text::FontEngine;
use std::sync::OnceLock;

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
        "spec" | "url" | "test_results" => Tone::Neutral,
        _ => Tone::Muted,
    }
}

fn artifact_badge_tone(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Tone {
    if artifact.kind == "test_results" {
        return match ctx
            .state
            .parsed_test_results(artifact)
            .map(|parsed| parsed.outcome)
        {
            Some(roger_state::logic::threads::test_results::TestOutcome::Failed) => Tone::Danger,
            Some(roger_state::logic::threads::test_results::TestOutcome::Passed) => Tone::Success,
            Some(roger_state::logic::threads::test_results::TestOutcome::Skipped) => Tone::Warning,
            _ => Tone::Muted,
        };
    }
    kind_tone(&artifact.kind)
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
    } else if artifact.kind == "test_results" {
        IconKind::CheckCircle2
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
                export::xs_button(
                    ctx,
                    "artifact-copy-link",
                    "Copy",
                    IconKind::Copy,
                    false,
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
    if versioned && !ctx.state.is_document_artifact(artifact) {
        actions.push(revisions::trigger(ctx, artifact));
    }
    actions.extend(document::header_actions(ctx, task, artifact));
    actions
}

pub fn export_actions(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let Some(artifact) = ctx.state.effective_artifact(&task.id) else {
        return Vec::new();
    };
    export::file_actions(ctx, artifact)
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

fn xs_badge(
    text: impl Into<String>,
    tone: Tone,
    outline: bool,
    mono: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = text.into();
    let (mut bg, _, fg) = tone.colors(tokens);
    if outline && matches!(tone, Tone::Muted) {
        bg = tokens.bg_selected;
    }
    Element::row(Role::Badge)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(16.0)
                .px(5.0)
                .align(roger_layout::Align::Center)
                .justify(roger_layout::Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(4.0)
        .child(Element::text(
            text,
            TextStyle {
                font: if mono { FontKind::Mono } else { FontKind::Sans },
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.4,
                color: fg,
                align: TextAlign::Center,
                wrap: false,
            },
        ))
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
                .h(42.0)
                .shrink(0.0)
                .padding(Edges::new(10.0, 10.0, 10.0, 12.0))
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            label(
                "All artifacts",
                tokens.size_xs,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .with_letter_spacing_em(0.01),
        )
        .child(xs_badge(groups.len().to_string(), Tone::Neutral, false, true, tokens))
        .child(roger_kit::spacer())
        .child(xs_icon_button(
            ctx,
            "artifact-rail-close",
            "Collapse all artifacts list",
            IconKind::PanelLeftClose,
            13.0,
            ArtifactsAction::SetRail(false).into(),
        ));
    let mut list = virtual_list(ctx.ui, RAIL_LIST, groups.len(), 59.0, tokens, |index| {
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
    let mut meta = wrapping_row(5.0)
        .child(xs_badge(
            artifact_kind_label(&artifact.kind),
            artifact_badge_tone(ctx, artifact),
            false,
            false,
            tokens,
        ));
    meta.style = meta.style.w_full().padding(Edges::new(0.0, 0.0, 0.0, 19.0));
    if index == 0 {
        meta = meta.child(xs_badge("Latest", Tone::Muted, true, false, tokens));
    }
    if group.versions.len() > 1 {
        meta = meta.child(xs_badge(
            format!("{} versions", group.versions.len()),
            Tone::Muted,
            true,
            false,
            tokens,
        ));
    }
    if artifact.decision_id.is_some() {
        meta = meta.child(xs_badge("Decision", Tone::Warning, true, false, tokens));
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
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(7.0)
                .align(Align::Center),
        )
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
    if ctx.state.is_annotation_history_open(&artifact.id) {
        return Some(chat::history_pane(ctx, task, artifact));
    }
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
    body.with_label(artifact.title.clone())
        .child(content)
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
        design::build(ctx, task, artifact)
    } else if artifact.kind == "test_results" {
        test_results::build(ctx, task, artifact)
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
                .min_h(32.0)
                .shrink(0.0)
                .px(12.0)
                .py(4.0)
                .gap(4.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0),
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
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let markdown = MarkdownView {
        events: Some(&events),
        state: Some(&view),
        size: ctx.tokens.size_md * ctx.state.artifact_zoom_scale(),
        ..MarkdownView::new(&key)
    };
    let mut root = markdown.view(source, ctx.tokens);
    normalize_artifact_markdown(&mut root, ctx.tokens);
    root
}

#[expect(clippy::too_many_arguments, reason = "markdown virtual render parameters")]
pub fn markdown_virtual(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    key: String,
    scroll_id: &str,
    reading_width: f32,
    source: &str,
    selection_region: String,
    marks: &[roger_kit::rich::HighlightMark<'_>],
) -> Option<Element> {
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
    let md = MarkdownView {
        events: Some(&events),
        state: Some(&view),
        size: ctx.tokens.size_md * ctx.state.artifact_zoom_scale(),
        ..MarkdownView::new(&key)
    };
    let blocks = md.parse_blocks(source);
    if blocks.len() <= 40 {
        return None;
    }
    let tokens = ctx.tokens;
    let focus_row = ctx
        .ui
        .pending_reveal_texts(&selection_region)
        .and_then(|texts| find_matching_block(&blocks, texts));
    let mut area =
        virtual_list_around(ctx.ui, scroll_id, blocks.len(), 36.0, focus_row, tokens, |index| {
        let (mut el, mut top) = md.render_block(&blocks, index, tokens);
        if index > 0
            && matches!(blocks[index - 1], roger_text::md::Block::Heading { level: 1, .. })
            && top >= 6.0
        {
            top -= 2.0;
        }
        normalize_artifact_markdown(&mut el, tokens);
        if !marks.is_empty() {
            roger_kit::rich::highlight_marks(&mut el, marks);
        }
        Element::row(Role::ListItem)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .shrink(0.0)
                    .justify(roger_layout::Justify::Center)
                    .padding(Edges::new(top, 0.0, 0.0, 0.0)),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .max_w(reading_width)
                            .shrink(0.0),
                    )
                    .child(el),
            )
    })
    .selection_region(selection_region);
    area.style.flex_grow = 1.0;
    area.style.width = Dim::Percent(100.0);
    area.style.padding = Edges::xy(28.0, 22.0);
    Some(area)
}

fn block_plain_text(block: &roger_text::md::Block, out: &mut String) {
    use roger_text::md::{Block, Inline, Slide};
    fn push_inlines(inlines: &[Inline], out: &mut String) {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Code(s) | Inline::Mention { text: s, .. } => {
                    out.push_str(s);
                }
                Inline::Break => out.push(' '),
                Inline::Strong(xs)
                | Inline::Emphasis(xs)
                | Inline::Strike(xs)
                | Inline::Link { content: xs, .. } => push_inlines(xs, out),
                Inline::Image { alt, .. } => out.push_str(alt),
            }
        }
    }
    match block {
        Block::Paragraph(xs) | Block::Heading { content: xs, .. } => push_inlines(xs, out),
        Block::Code { code, .. } => out.push_str(code),
        Block::Mermaid { source, .. } => out.push_str(source),
        Block::Rule => {}
        Block::Carousel(slides) => {
            for slide in slides {
                match slide {
                    Slide::Image { alt, .. } => {
                        out.push_str(alt);
                        out.push(' ');
                    }
                    Slide::Blocks(bs) => {
                        for b in bs {
                            block_plain_text(b, out);
                            out.push(' ');
                        }
                    }
                }
            }
        }
        Block::Table { head, rows, .. } => {
            for cell in head {
                push_inlines(cell, out);
                out.push(' ');
            }
            for row in rows {
                for cell in row {
                    push_inlines(cell, out);
                    out.push(' ');
                }
            }
        }
        Block::Quote(bs) | Block::Alert { body: bs, .. } => {
            for b in bs {
                block_plain_text(b, out);
                out.push(' ');
            }
        }
        Block::List { items, .. } => {
            for item in items {
                for b in &item.body {
                    block_plain_text(b, out);
                    out.push(' ');
                }
            }
        }
    }
}

fn find_matching_block(blocks: &[roger_text::md::Block], texts: &[String]) -> Option<usize> {
    let tidy = |s: &str| {
        let words: Vec<&str> = s.split_whitespace().collect();
        words.join(" ").to_lowercase()
    };
    let needles: Vec<String> = texts
        .iter()
        .map(|text| tidy(text.trim().lines().next().unwrap_or_default()))
        .filter(|needle| !needle.is_empty())
        .collect();
    if needles.is_empty() {
        return None;
    }
    let mut buf = String::new();
    for needle in &needles {
        for (idx, block) in blocks.iter().enumerate() {
            buf.clear();
            block_plain_text(block, &mut buf);
            if tidy(&buf).contains(needle) {
                return Some(idx);
            }
        }
    }
    None
}

static ARTIFACT_FONT_ENGINE: OnceLock<FontEngine> = OnceLock::new();

fn font_engine() -> &'static FontEngine {
    ARTIFACT_FONT_ENGINE.get_or_init(FontEngine::new)
}

pub(crate) fn clear_caches() {
    lines::clear_cache();
    if let Some(engine) = ARTIFACT_FONT_ENGINE.get() {
        engine.clear_cache();
    }
}

fn normalize_artifact_markdown(el: &mut Element, tokens: &ResolvedTokens) {
    if el.style.grid_columns > 0 {
        rebuild_artifact_table(el, tokens);
        return;
    }
    for i in 0..el.children.len().saturating_sub(1) {
        if is_h1(&el.children[i]) && el.children[i + 1].style.margin.top >= 6.0 {
            el.children[i + 1].style.margin.top -= 2.0;
        }
    }
    for child in &mut el.children {
        normalize_artifact_markdown(child, tokens);
    }
}

fn is_h1(el: &Element) -> bool {
    if el.role != Role::Heading {
        return false;
    }
    match &el.kind {
        ElementKind::RichText { text, .. } => text.size >= 17.0,
        ElementKind::Text { style, .. } => style.size >= 17.0,
        _ => false,
    }
}

fn is_file_link_span(span: &TextSpan) -> bool {
    matches!(
        span.action.as_ref(),
        Some(UiAction::Feature(feature))
            if matches!(
                feature.as_ref(),
                FeatureAction::Documents(DocumentsAction::Event {
                    event: MdEvent::OpenFile { .. },
                    ..
                })
            )
    )
}

fn measure_rich_line_width(rich: &RichText) -> f32 {
    let engine = font_engine();
    let mut width = 0.0;
    for span in &rich.spans {
        let style = TextStyle {
            font: span.font,
            size: span.size,
            weight: span.weight,
            line_height: rich.line_height,
            color: span.color,
            align: rich.align,
            wrap: false,
        };
        width += engine.measure(&span.text, &style, None).width;
        if let Some(chip) = span.chip {
            width += chip.pad_x * 2.0;
        }
        if is_file_link_span(span) {
            width += 18.0;
        }
    }
    width
}

fn rebuild_artifact_table(el: &mut Element, tokens: &ResolvedTokens) {
    let cols = usize::from(el.style.grid_columns);
    if cols == 0 || el.children.is_empty() {
        return;
    }
    let old_cells = std::mem::take(&mut el.children);
    let row_count = old_cells.len().div_ceil(cols);
    let mut col_widths = vec![16.0_f32; cols];
    let mut rows: Vec<Vec<Element>> = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let mut row_cells = Vec::with_capacity(cols);
        for (c, col_w) in col_widths.iter_mut().enumerate() {
            let idx = r * cols + c;
            if let Some(mut cell) = old_cells.get(idx).cloned() {
                cell.children.retain(|ch| ch.style.inset.is_none());
                normalize_table_text(&mut cell);
                let natural = measure_cell_natural_width(&cell) + 16.0;
                *col_w = col_w.max(natural);
                row_cells.push(cell);
            }
        }
        rows.push(row_cells);
    }
    let border_color = match tokens.theme {
        ThemeMode::Dark => tokens.border_subtle,
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.1),
    };
    let head_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.05),
        ThemeMode::Light => Color::rgb(244.0 / 255.0, 244.0 / 255.0, 245.0 / 255.0),
    };
    let mut table = Element::column(Role::Region)
        .with_style(LayoutStyle {
            margin: el.style.margin,
            ..LayoutStyle::column().w_full().clip()
        })
        .with_border(Border::new(1.0, border_color))
        .with_radius(tokens.radius_md);
    for (r, row_cells) in rows.into_iter().enumerate() {
        if r > 0 {
            table = table.child(
                Element::container(Role::Separator)
                    .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                    .with_background(border_color),
            );
        }
        let mut row_el = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .align(Align::Stretch),
        );
        if r == 0 {
            row_el = row_el.with_background(head_bg).with_radii(CornerRadii {
                tl: tokens.radius_md - 1.0,
                tr: tokens.radius_md - 1.0,
                br: 0.0,
                bl: 0.0,
            });
        }
        for (c, mut cell) in row_cells.into_iter().enumerate() {
            if c > 0 {
                row_el = row_el.child(
                    Element::container(Role::Separator)
                        .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                        .with_background(border_color),
                );
            }
            let mut style = LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .w(col_widths[c])
                .min_w(0.0)
                .padding(Edges::xy(8.0, 5.0));
            style.height = Dim::Auto;
            cell.style = style;
            cell.background = None;
            cell.radii = CornerRadii::zero();
            row_el = row_el.child(cell);
        }
        table = table.child(row_el);
    }
    *el = table;
}

fn measure_cell_natural_width(el: &Element) -> f32 {
    let mut best = 0.0_f32;
    if let ElementKind::RichText { text, .. } = &el.kind {
        best = best.max(measure_rich_line_width(text));
    }
    for child in &el.children {
        best = best.max(measure_cell_natural_width(child));
    }
    best
}

fn normalize_table_text(el: &mut Element) {
    if let ElementKind::RichText { text, .. } = &mut el.kind {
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
