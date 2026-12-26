use crate::features::widgets::{banner, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, DocMode, DocumentAction, Edges, FontKind, FontWeight, IconKind, Role,
    UiAction,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::{Align, Element, ElementKind, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::features::artifacts::documents::Conflict;
use roger_state::fields::artifact_field;

const EDITOR_LINES: usize = 100_000;

pub fn action(action: DocumentAction) -> UiAction {
    ArtifactsAction::Document(action).into()
}

pub fn mode(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> DocMode {
    let locked = ctx.state.is_artifact_truncated(&artifact.id)
        || ctx.state.side_chat_draft(&artifact.id).is_some();
    if locked {
        return DocMode::Read;
    }
    ctx.state.features.artifacts.documents.mode(&artifact.id)
}

pub fn toolbar(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    leading: Vec<Element>,
    trailing: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let group = |gap: f32| {
        Element::row(Role::Region).with_style(LayoutStyle::row().gap(gap).align(Align::Center))
    };
    let mut left = group(8.0);
    if !ctx.state.is_artifact_truncated(&artifact.id) {
        left = left.child(mode_tabs(ctx, artifact));
    }
    let mut right = group(6.0);
    if ctx.state.side_chat_draft(&artifact.id).is_none() {
        right = right.children(save_buttons(ctx, artifact));
    }
    let row = Element::row(Role::Region)
        .with_test_id("artifact-toolbar")
        .with_label("Document controls")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .shrink(0.0)
                .padding(Edges::xy(12.0, 6.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(roger_layout::Justify::SpaceBetween),
        )
        .with_background(tokens.bg_surface)
        .child(left.children(leading))
        .child(right.children(trailing));
    let mut wrapped = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(row)
        .child(roger_kit::divider(tokens));
    wrapped.style.min_width = roger_layout::Dim::Px(0.0);
    wrapped
}

fn mode_tabs(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let shown = mode(ctx, artifact);
    let script = artifact.kind == "script";
    let (read, edit) = if ctx.state.is_diagram_artifact(&artifact.id) {
        ("Diagram", "Source")
    } else if script {
        ("Formatted", "Edit")
    } else {
        ("Read", "Source")
    };
    let split = (!script).then_some(("artifact-mode-split", "Split Edit", DocMode::Split));
    let tabs = [("artifact-mode-read", read, DocMode::Read)]
        .into_iter()
        .chain(split)
        .chain([("artifact-mode-source", edit, DocMode::Source)]);
    let mut row = Element::row(Role::TabList)
        .with_label("View mode")
        .with_style(LayoutStyle::row().gap(2.0).align(Align::Center))
        .arrow_navigation(true);
    for (id, text, target) in tabs {
        let selected = shown == target;
        let set = DocumentAction::SetMode {
            artifact_id: artifact.id.clone(),
            mode: target,
        };
        row = row.child(
            small_button(ctx, id, text, variant(selected), None, action(set))
                .with_role(Role::Tab)
                .with_selected(selected),
        );
    }
    if script {
        let source = ctx.state.artifact_text(&artifact.id).unwrap_or_default();
        let language = super::document::script_language(artifact, source);
        row = row.child(
            text_line(language, ctx.tokens.size_xs, ctx.tokens.text_muted)
                .with_test_id("artifact-language"),
        );
    }
    row
}

fn variant(selected: bool) -> ButtonVariant {
    if selected {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Ghost
    }
}

fn save_buttons(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Vec<Element> {
    let id = &artifact.id;
    if ctx.state.is_artifact_truncated(id) {
        return Vec::new();
    }
    let dirty = ctx.state.is_artifact_dirty(id);
    let saving = ctx.state.features.artifacts.documents.is_saving(id);
    let mut buttons = Vec::new();
    if dirty {
        buttons.push(small_button(
            ctx,
            "artifact-discard",
            "Discard",
            ButtonVariant::Ghost,
            Some(IconKind::RotateCcw),
            ArtifactsAction::Discard(id.clone()).into(),
        ));
    }
    let text = match (saving, dirty) {
        (true, _) => "Saving…",
        (false, true) => "Save*",
        (false, false) => "Saved",
    };
    let save = small_button(
        ctx,
        "artifact-save",
        text,
        if dirty && !saving {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Ghost
        },
        None,
        ArtifactsAction::Save(id.clone()).into(),
    )
    .with_tooltip("Save as new revision (⌘S)")
    .with_disabled(!dirty || saving);
    buttons.push(save);
    buttons
}

pub fn conflict(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let id = &artifact.id;
    let button = |test_id: &str, text: &str, variant: ButtonVariant, action: UiAction| {
        small_button(ctx, test_id, text, variant, None, action)
    };
    let overwrite = |text: &str| {
        let overwrite = action(DocumentAction::Overwrite(id.clone()));
        button("artifact-overwrite", text, ButtonVariant::Danger, overwrite)
    };
    let keep = || {
        let keep = action(DocumentAction::KeepEditing(id.clone()));
        button(
            "artifact-keep-editing",
            "Keep editing",
            ButtonVariant::Ghost,
            keep,
        )
    };
    let (title, message, actions) = match ctx.state.document_conflict(id)? {
        Conflict::NewVersion(version) => (
            format!("v{version} was saved while you were editing"),
            "Overwriting puts your text on top of it. It stays in the revision history."
                .to_string(),
            vec![
                overwrite("Overwrite"),
                button(
                    "artifact-discard-edits",
                    "Discard my edits",
                    ButtonVariant::Secondary,
                    ArtifactsAction::Discard(id.clone()).into(),
                ),
            ],
        ),
        Conflict::FileChanged(_) => (
            "The file changed on disk".to_string(),
            "Nothing was saved. Saving would overwrite changes made outside this editor."
                .to_string(),
            vec![
                overwrite("Overwrite file"),
                button(
                    "artifact-use-file",
                    "Use file's version",
                    ButtonVariant::Secondary,
                    action(DocumentAction::UseFile(id.clone())),
                ),
                keep(),
            ],
        ),
        Conflict::Unverified(reason) => (
            "Couldn't check the file before saving".to_string(),
            reason,
            vec![overwrite("Overwrite file"), keep()],
        ),
    };
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(12.0, 6.0)),
            )
            .child(banner(
                ctx,
                "artifact-conflict",
                Tone::Warning,
                &title,
                &message,
                actions,
            )),
    )
}

fn source_field(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    source: &str,
    name: String,
) -> Element {
    let mut field = text_field(
        ctx.ui,
        &artifact_field(&artifact.id),
        FieldProps {
            value: Some(source),
            size: ctx.tokens.size_sm,
            lines: 2..=EDITOR_LINES,
            ..FieldProps::default()
        },
        ctx.tokens,
    )
    .with_label(name);
    if let ElementKind::Editor(spec) = &mut field.kind {
        spec.style.font = FontKind::Mono;
    }
    field.style.width = roger_layout::Dim::Percent(100.0);
    field.style.min_height = roger_layout::Dim::Px(0.0);
    field.style.flex_grow = 1.0;
    field.style.flex_shrink = 1.0;
    field
}

fn pane() -> Element {
    Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .grow(1.0)
            .shrink(1.0)
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .clip(),
    )
}

pub fn source(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, source: &str) -> Element {
    let name = format!("Edit {} source", artifact.title);
    pane()
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::all(14.0))
                .clip(),
        )
        .child(source_field(ctx, artifact, source, name))
}

pub fn split(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    source: &str,
    preview: Element,
) -> Element {
    let tokens = ctx.tokens;
    let language = if artifact.kind == "mermaid" {
        "Mermaid Source"
    } else {
        "Markdown Source"
    };
    let state = if ctx.state.is_artifact_dirty(&artifact.id) {
        "Unsaved".to_string()
    } else {
        format!("v{}", artifact.version)
    };
    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(28.0)
                .shrink(0.0)
                .px(12.0)
                .align(Align::Center)
                .justify(roger_layout::Justify::SpaceBetween),
        )
        .with_background(tokens.bg_surface)
        .child(label(
            language,
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(
            text_line(state, tokens.size_xs, tokens.text_muted).with_test_id("artifact-edit-state"),
        );
    let body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::all(10.0))
                .clip(),
        )
        .child(source_field(
            ctx,
            artifact,
            source,
            format!("Edit {}", artifact.title),
        ));
    let editor = pane()
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(head)
        .child(body);
    Element::row(Role::Region)
        .with_test_id("artifact-split")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .align(Align::Stretch),
        )
        .child(editor)
        .child(pane().child(preview))
}
