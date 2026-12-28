use super::{
    chat, comments, diagram, editing, export, json_viewer, lines, markdown, markdown_virtual,
    revisions, selection, text,
};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{DocMode, Edges, Role};
use roger_kit::{scroll_area, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::logic::threads::video::is_video_artifact;
use roger_text::highlight::Language;

const READING_WIDTH: f32 = 780.0;

pub fn header_actions(
    ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    artifact: &OrchArtifact,
) -> Vec<Element> {
    let mut actions = vec![chat::toggle(ctx, artifact)];
    actions.extend(export::file_actions(ctx, artifact));
    actions
}

pub fn comments_panel(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    if ctx.state.shown_side_chat(&artifact.id).is_some() {
        return None;
    }
    let commentable =
        !matches!(artifact.kind.as_str(), "image" | "url") && !is_video_artifact(artifact);
    (commentable && ctx.state.comments_shown(&artifact.id)).then(|| comments::rail(ctx, artifact))
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let source = match text(ctx, artifact) {
        Ok(source) => source,
        Err(state) => return *state,
    };
    let mut column = Element::column(Role::Region)
        .with_test_id("artifact-editor")
        .with_label(artifact.title.clone())
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .with_background(ctx.tokens.bg_chat);
    if ctx.state.is_artifact_truncated(&artifact.id) {
        let notice = banner(
            ctx,
            "artifact-truncated",
            Tone::Warning,
            "Only the start of this file is shown",
            "It is too large to edit here.",
            Vec::new(),
        );
        column = column.child(inset(notice));
    }
    let mut trailing = Vec::new();
    let zoomable = !ctx.state.is_json_artifact(artifact)
        && artifact.kind != "script"
        && editing::mode(ctx, artifact) != DocMode::Source;
    if zoomable {
        trailing.push(editing::zoom_controls(ctx));
    }
    trailing.push(export::copy_content(ctx, artifact));
    trailing.push(comments::toggle(ctx, artifact));
    column = column
        .children(chat::branch_bar(ctx, artifact))
        .child(editing::toolbar(ctx, artifact, Vec::new(), trailing))
        .children(editing::conflict(ctx, artifact));
    let main = if let Some((compare_bar, compare_body)) = revisions::comparison_parts(ctx, task, artifact) {
        column = column.child(compare_bar);
        compare_body
    } else {
        let edited = ctx.state.side_chat_draft(&artifact.id);
        let edited = edited.or_else(|| ctx.state.document_text(&artifact.id));
        let shown = edited.unwrap_or(source);
        let body = match editing::mode(ctx, artifact) {
            DocMode::Read => reading(ctx, task, artifact, shown),
            DocMode::Source => editing::source(ctx, artifact, shown),
            DocMode::Split => {
                let preview = reading(ctx, task, artifact, shown);
                editing::split(ctx, artifact, shown, preview)
            }
        };
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .h_full()
                    .min_w(0.0)
                    .min_h(0.0)
                    .clip(),
            )
            .child(body)
            .children(selection::quote_card(ctx, artifact))
            .children(selection::toolbar(ctx, artifact))
    };
    let workspace = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .align(Align::Stretch)
                .clip(),
        )
        .child(main)
        .children(comments_panel(ctx, artifact));
    column.child(workspace)
}

fn inset(child: Element) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(12.0, 6.0)),
        )
        .child(child)
}

fn reading(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact, source: &str) -> Element {
    if ctx.state.is_diagram_artifact(&artifact.id) {
        return diagram::view(ctx, artifact, source);
    }
    if let Some(json) = ctx.state.artifact_json_view(artifact, source) {
        return json_viewer::build_artifact(ctx, artifact, &json);
    }
    if artifact.kind == "script" {
        return script_lines(ctx, artifact, source);
    }
    let key = format!("orch-art-{}", artifact.id);
    let id = format!("artifact-read-{}", artifact.id);
    let reading_width = READING_WIDTH * ctx.state.artifact_zoom_scale();
    if let Some(area) = markdown_virtual(
        ctx,
        task,
        key.clone(),
        &id,
        reading_width,
        source,
        selection::region(artifact),
    ) {
        return area;
    }
    let mut rendered = markdown(ctx, task, key, source);
    if let Some(quote) = ctx.state.features.chats.highlighted_quote.as_deref() {
        roger_kit::rich::highlight_text(&mut rendered, &[quote], ctx.tokens.warning.with_alpha(0.24));
    }
    let page = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .max_w(reading_width)
                .shrink(0.0),
        )
        .child(rendered)
        .selection_region(selection::region(artifact));
    let mut area = scroll_area(ctx.ui, &id, ctx.tokens).child(page);
    area.style.flex_grow = 1.0;
    area.style.width = roger_layout::Dim::Percent(100.0);
    area.style.padding = Edges::xy(28.0, 22.0);
    area.style.align_items = Align::Center;
    area
}

fn script_lines(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, source: &str) -> Element {
    let code = lines::Code {
        list: &format!("artifact-script:{}", artifact.id),
        row: "artifact-script-line",
        label: format!("{} formatted script", artifact.title),
        numbered: true,
        language: Language::from_fence(&script_language(artifact, source)),
        marked: None,
    };
    lines::list_text(ctx, code, source).selection_region(selection::region(artifact))
}

pub(super) fn script_language(artifact: &OrchArtifact, source: &str) -> String {
    let declared = artifact.metadata["language"].as_str().map(str::trim);
    if let Some(declared) = declared.filter(|language| !language.is_empty()) {
        return declared.to_lowercase();
    }
    let named = artifact.path.as_deref().and_then(Language::from_path);
    if let Some(language) = named.or_else(|| Language::from_path(&artifact.title)) {
        return language.name().to_string();
    }
    let first = source.lines().next().unwrap_or_default().to_ascii_lowercase();
    let runs = |name: &str| first.starts_with("#!") && first.contains(name);
    if runs("python") {
        "python".to_string()
    } else if runs("node") || runs("bun") || runs("deno") {
        "javascript".to_string()
    } else {
        "bash".to_string()
    }
}
