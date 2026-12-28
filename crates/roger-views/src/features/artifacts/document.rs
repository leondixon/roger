use super::{
    chat, comments, diagram, editing, export, json_viewer, lines, markdown, markdown_virtual,
    revisions, selection, text,
};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{Border, CursorKind, DocMode, DocumentAction, Edges, FontWeight, IconKind, Role};
use roger_kit::{label, rich::HighlightMark, scroll_area, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::logic::threads::video::is_video_artifact;
use roger_text::highlight::Language;

const READING_WIDTH: f32 = 780.0;

pub fn header_actions(
    ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    artifact: &OrchArtifact,
) -> Vec<Element> {
    let mut actions = Vec::new();
    if !ctx.state.is_document_artifact(artifact) {
        actions.push(chat::toggle(ctx, artifact));
    }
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
    trailing.push(history_button(ctx, artifact));
    trailing.push(notes_chip(ctx, artifact));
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
        .child(main);
    column.child(workspace)
}

fn history_button(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let history_open = ctx.state.is_annotation_history_open(&artifact.id);
    let resolved_count = ctx.state.resolved_artifact_side_chats(&artifact.id).len();
    let commit_count = ctx
        .state
        .features
        .artifacts
        .revisions
        .get(&artifact.id)
        .map_or(0, Vec::len);
    let text = if resolved_count > 0 || commit_count > 1 {
        format!("History ({})", resolved_count + commit_count)
    } else {
        "History".to_string()
    };
    editing::bar_button(
        ctx,
        "artifact-history-toggle",
        text,
        Some(IconKind::History),
        if history_open {
            editing::BarButtonTone::Active
        } else {
            editing::BarButtonTone::Default
        },
        false,
        editing::action(DocumentAction::OpenAnnotationHistory(artifact.id.clone())),
    )
    .with_checked(Some(history_open))
    .with_tooltip("View resolved notes and commit history")
}

fn notes_chip(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let id = "artifact-notes-chip";
    let open_chats = ctx.state.open_artifact_side_chats(&artifact.id);
    let open_count = open_chats.len();
    let shown = ctx.state.shown_side_chat(&artifact.id);
    let active = shown.is_some();
    let active_idx = shown
        .and_then(|s| open_chats.iter().position(|c| c.id == s.id))
        .map(|i| i + 1);
    let text = if let Some(idx) = active_idx {
        if open_count == 1 {
            format!("{idx} / 1 note")
        } else {
            format!("{idx} / {open_count} notes")
        }
    } else if open_count == 0 {
        "All resolved".to_string()
    } else if open_count == 1 {
        "1 note".to_string()
    } else {
        format!("{open_count} notes")
    };
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let accent = if open_count == 0 {
        tokens.success
    } else {
        tokens.spark
    };
    let (bg, border) = if active || hovered {
        (accent.with_alpha(0.18), accent.with_alpha(0.5))
    } else {
        (accent.with_alpha(0.10), accent.with_alpha(0.30))
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_tooltip("Toggle annotation threads")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(
            1.0,
            if focused { tokens.focus_ring } else { border },
        ))
        .with_radius(999.0)
        .with_action(editing::action(DocumentAction::ToggleSideChat(
            artifact.id.clone(),
        )))
        .with_selected(active)
        .with_checked(Some(active))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(accent)
                .with_radius(3.0),
        )
        .child(label(text, tokens.size_2xs, FontWeight::Medium, accent))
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
    let marks = collect_highlight_marks(ctx, artifact);
    if let Some(area) = markdown_virtual(
        ctx,
        task,
        key.clone(),
        &id,
        reading_width,
        source,
        selection::region(artifact),
        &marks,
    ) {
        return area;
    }
    let mut rendered = markdown(ctx, task, key, source);
    if !marks.is_empty() {
        roger_kit::rich::highlight_marks(&mut rendered, &marks);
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

fn collect_highlight_marks<'a>(
    ctx: &'a RenderCtx<'a>,
    artifact: &OrchArtifact,
) -> Vec<HighlightMark<'a>> {
    let tokens = ctx.tokens;
    let shown = ctx.state.shown_side_chat(&artifact.id);
    let open_chats = ctx.state.open_artifact_side_chats(&artifact.id);
    let mut marks = Vec::new();
    for chat in open_chats {
        let Some(quote) = chat
            .anchor
            .as_ref()
            .and_then(|q| q.text.as_deref())
            .filter(|q| !q.is_empty())
        else {
            continue;
        };
        let is_active = shown.is_some_and(|s| s.id == chat.id);
        marks.push(HighlightMark {
            quote,
            fill: if is_active {
                tokens.spark.with_alpha(0.22)
            } else {
                tokens.spark.with_alpha(0.11)
            },
            border: is_active.then(|| Border::new(1.0, tokens.spark.with_alpha(0.6))),
            hover_id: Some(format!("note-mark-{}", chat.id)),
            action: Some(editing::action(DocumentAction::SelectSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            })),
        });
    }
    if let Some(shown_chat) = shown.filter(|chat| chat.status != "open") {
        if let Some(quote) = shown_chat
            .anchor
            .as_ref()
            .and_then(|q| q.text.as_deref())
            .filter(|q| !q.is_empty())
        {
            marks.push(HighlightMark {
                quote,
                fill: tokens.success.with_alpha(0.14),
                border: Some(Border::new(1.0, tokens.success.with_alpha(0.45))),
                hover_id: Some(format!("note-mark-{}", shown_chat.id)),
                action: Some(editing::action(DocumentAction::SelectSideChat {
                    artifact_id: artifact.id.clone(),
                    chat_id: shown_chat.id.clone(),
                })),
            });
        }
    }
    if let Some(quote) = ctx
        .state
        .features
        .chats
        .highlighted_quote
        .as_deref()
        .filter(|q| !q.is_empty())
    {
        if !marks.iter().any(|mark| mark.quote == quote) {
            marks.push(HighlightMark {
                quote,
                fill: tokens.warning.with_alpha(0.24),
                border: None,
                hover_id: None,
                action: None,
            });
        }
    }
    marks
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
