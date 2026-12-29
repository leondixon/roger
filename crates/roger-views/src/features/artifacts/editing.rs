use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactZoom, ArtifactsAction, Border, Color, CursorKind, DocMode, DocumentAction, Edges,
    FontKind, FontWeight, IconKind, Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::{Align, Element, ElementKind, Justify, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::features::artifacts::documents::Conflict;
use roger_state::features::artifacts::{ARTIFACT_ZOOM_MAX, ARTIFACT_ZOOM_MIN};
use roger_state::fields::artifact_field;

const EDITOR_LINES: usize = 100_000;

pub fn action(action: DocumentAction) -> UiAction {
    ArtifactsAction::Document(action).into()
}

pub fn mode(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> DocMode {
    if ctx.state.is_artifact_truncated(&artifact.id) {
        return DocMode::Read;
    }
    if let Some(chosen) = ctx
        .state
        .features
        .artifacts
        .documents
        .explicit_mode(&artifact.id)
    {
        return chosen;
    }
    if let Some(source) = ctx.state.document_text(&artifact.id) {
        if let Some(view) = ctx.state.artifact_json_view(artifact, source) {
            if !view.parses() {
                return DocMode::Source;
            }
        }
    }
    DocMode::Read
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarButtonTone {
    Default,
    Active,
    Primary,
}

pub(crate) fn bar_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    icon: Option<IconKind>,
    tone: BarButtonTone,
    disabled: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let text = text.into();
    let hovered = !disabled && ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let active = tone == BarButtonTone::Active;
    let (bg, border, fg) = match tone {
        BarButtonTone::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        ),
        BarButtonTone::Active => (tokens.accent_soft, tokens.accent_border, tokens.accent_text),
        BarButtonTone::Default if hovered => (
            tokens.bg_surface_hover,
            tokens.border_medium,
            tokens.text_primary,
        ),
        BarButtonTone::Default => (tokens.bg_chat, tokens.border_subtle, tokens.text_primary),
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(9.0)
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_selected(active)
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        });
    if let Some(kind) = icon {
        el = el.child(Element::icon(kind, fg, 12.0));
    }
    if !text.is_empty() {
        el = el.child(label(text, tokens.size_2xs, FontWeight::Medium, fg));
    }
    if disabled {
        el = el.with_effects(0.48, 0.0, 0.0);
    }
    el
}

pub(crate) fn zoom_controls(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let zoom = ctx.state.artifact_zoom();
    let at_min = zoom <= ARTIFACT_ZOOM_MIN;
    let at_max = zoom >= ARTIFACT_ZOOM_MAX;

    let step_btn = |id: &str, name: &str, tip: &str, icon: IconKind, disabled: bool, step: ArtifactZoom| {
        let hovered = !disabled && ctx.is_hovered(id);
        let focused = !disabled && ctx.is_focused(id);
        let fg = if disabled {
            tokens.text_muted
        } else if hovered {
            tokens.text_strong
        } else {
            tokens.text_secondary
        };
        let mut btn = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_tooltip(tip)
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(6.0)
                    .shrink(0.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_border(Border::new(
                1.0,
                if focused {
                    tokens.focus_ring
                } else {
                    Color::TRANSPARENT
                },
            ))
            .with_radius(4.0)
            .with_action(ArtifactsAction::Zoom(step).into())
            .with_disabled(disabled)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(if disabled {
                CursorKind::Default
            } else {
                CursorKind::Pointer
            })
            .child(Element::icon(icon, fg, 12.0));
        if disabled {
            btn = btn.with_effects(0.45, 0.0, 0.0);
        }
        btn
    };

    let reset_id = "artifact-zoom-reset";
    let reset_hovered = ctx.is_hovered(reset_id);
    let reset_focused = ctx.is_focused(reset_id);
    let reset_fg = if zoom != 100 || reset_hovered {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let reset_btn = Element::row(Role::Button)
        .with_test_id(reset_id)
        .with_label(format!("{zoom}%"))
        .with_tooltip("Reset zoom to 100% (0)")
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .min_w(40.0)
                .px(6.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if reset_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(
            1.0,
            if reset_focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(4.0)
        .with_action(ArtifactsAction::Zoom(ArtifactZoom::Reset).into())
        .with_focusable(true)
        .with_focused(reset_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::text(
            format!("{zoom}%"),
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.0,
                color: reset_fg,
                align: TextAlign::Center,
                wrap: false,
            },
        ));

    Element::row(Role::Region)
        .with_test_id("artifact-zoom-controls")
        .with_label("Artifact zoom")
        .with_style(
            LayoutStyle::row()
                .gap(2.0)
                .padding(Edges::all(2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(step_btn(
            "artifact-zoom-out",
            "Zoom out",
            "Zoom out (-)",
            IconKind::ZoomOut,
            at_min,
            ArtifactZoom::Out,
        ))
        .child(reset_btn)
        .child(step_btn(
            "artifact-zoom-in",
            "Zoom in",
            "Zoom in (+)",
            IconKind::ZoomIn,
            at_max,
            ArtifactZoom::In,
        ))
}

pub fn toolbar(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    leading: Vec<Element>,
    trailing: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let group = |gap: f32| {
        Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .gap(gap)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .max_w_full(),
        )
    };
    let mut left = group(6.0);
    if !ctx.state.is_artifact_truncated(&artifact.id) {
        left = left.child(mode_tabs(ctx, artifact));
    }
    if let Some(path) = artifact.path.as_deref().filter(|p| !p.is_empty()) {
        left = left.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().max_w(260.0).shrink(1.0).min_w(0.0).clip())
                .with_tooltip(path.to_string())
                .child(roger_kit::mono_line(path, tokens.size_2xs, tokens.text_muted).ellipsis()),
        );
    }
    let mut right = group(6.0);
    right = right.children(save_buttons(ctx, artifact));
    let all_rail_w = if ctx.state.features.artifacts.rail {
        (ctx.viewport.width * 0.42).clamp(210.0, 284.0)
    } else {
        0.0
    };
    let side_chat_w = if ctx.state.shown_side_chat(&artifact.id).is_some() {
        (ctx.viewport.width * 0.38).clamp(350.0, 450.0)
    } else {
        0.0
    };
    let narrow = ctx.viewport.width - all_rail_w - side_chat_w < 470.0;
    let bar_style = if narrow {
        LayoutStyle::column()
            .w_full()
            .min_w(0.0)
            .min_h(40.0)
            .shrink(0.0)
            .padding(Edges::xy(12.0, 5.0))
            .gap(8.0)
            .align(Align::Start)
    } else {
        LayoutStyle::row()
            .w_full()
            .min_w(0.0)
            .min_h(40.0)
            .shrink(0.0)
            .padding(Edges::xy(12.0, 5.0))
            .gap(8.0)
            .align(Align::Center)
            .justify(Justify::SpaceBetween)
            .wrapping()
    };
    let row = Element::container(Role::Region)
        .with_test_id("artifact-toolbar")
        .with_label("Document controls")
        .with_style(bar_style)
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

pub(super) fn seg_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    icon: IconKind,
    selected: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if selected {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let bg = if selected {
        tokens.bg_surface_active
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Tab)
        .with_test_id(id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(bg)
        .with_radius(4.0)
        .with_action(action)
        .with_selected(selected)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 12.0))
        .child(label(text, tokens.size_2xs, FontWeight::Medium, fg))
}

fn mode_tabs(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let shown = mode(ctx, artifact);
    let is_json = ctx.state.is_json_artifact(artifact);
    let script = artifact.kind == "script" && !is_json;
    let (read, edit) = if ctx.state.is_diagram_artifact(&artifact.id) {
        ("Diagram", "Source")
    } else if is_json {
        ("Formatted", "Source")
    } else if script {
        ("Formatted", "Edit")
    } else {
        ("Read", "Source")
    };
    let split = (!script && !is_json).then_some((
        "artifact-mode-split",
        "Split Edit",
        IconKind::Columns2,
        DocMode::Split,
    ));
    let tabs = [("artifact-mode-read", read, IconKind::Eye, DocMode::Read)]
        .into_iter()
        .chain(split)
        .chain([(
            "artifact-mode-source",
            edit,
            IconKind::Code,
            DocMode::Source,
        )]);
    let mut seg = Element::row(Role::TabList)
        .with_label("View mode")
        .with_style(
            LayoutStyle::row()
                .gap(2.0)
                .padding(Edges::all(2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .arrow_navigation(true);
    for (id, text, icon, target) in tabs {
        let selected = shown == target;
        let set = DocumentAction::SetMode {
            artifact_id: artifact.id.clone(),
            mode: target,
        };
        seg = seg.child(seg_button(ctx, id, text, icon, selected, action(set)));
    }
    if !script {
        return seg;
    }
    let source = ctx.state.artifact_text(&artifact.id).unwrap_or_default();
    let language = super::document::script_language(artifact, source);
    let (lang_bg, _, lang_fg) = Tone::Success.colors(tokens);
    let pill = Element::row(Role::Badge)
        .with_test_id("artifact-language")
        .with_label(language.clone())
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(lang_bg)
        .with_radius(4.0)
        .child(Element::text(
            language.to_uppercase(),
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_2xs,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: lang_fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(seg)
        .child(pill)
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
        buttons.push(bar_button(
            ctx,
            "artifact-discard",
            "Discard",
            Some(IconKind::Undo2),
            BarButtonTone::Default,
            false,
            ArtifactsAction::Discard(id.clone()).into(),
        ));
    }
    let text = match (saving, dirty) {
        (true, _) => "Saving…",
        (false, true) => "Save*",
        (false, false) => "Saved",
    };
    let save = bar_button(
        ctx,
        "artifact-save",
        text,
        Some(IconKind::Save),
        BarButtonTone::Primary,
        !dirty || saving,
        ArtifactsAction::Save(id.clone()).into(),
    )
    .with_tooltip("Save as new revision (⌘S)");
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
            size: 12.5,
            lines: 2..=EDITOR_LINES,
            ..FieldProps::default()
        },
        ctx.tokens,
    )
    .with_label(name);
    if let ElementKind::Editor(spec) = &mut field.kind {
        spec.style.font = FontKind::Mono;
        spec.style.line_height = 1.65;
    }
    field.border = None;
    field.background = Some(ctx.tokens.bg_chat);
    field.style.width = roger_layout::Dim::Percent(100.0);
    field.style.min_height = roger_layout::Dim::Px(0.0);
    field.style.flex_grow = 1.0;
    field.style.flex_shrink = 1.0;
    field
}

fn pane() -> Element {
    Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w(0.0)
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
                .padding(Edges::xy(26.0, 20.0))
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
                .h(29.0)
                .shrink(0.0)
                .px(12.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .with_background(tokens.bg_sidebar)
        .child(label(
            language,
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(
            Element::text(
                state,
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_xs,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_test_id("artifact-edit-state"),
        );
    let body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::xy(20.0, 18.0))
                .clip(),
        )
        .child(source_field(
            ctx,
            artifact,
            source,
            format!("Edit {}", artifact.title),
        ));
    let editor = pane()
        .child(head)
        .child(roger_kit::divider(tokens))
        .child(body);
    let divider = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);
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
        .child(divider)
        .child(pane().child(preview))
}
