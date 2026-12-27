use super::editing::action;
use crate::features::widgets::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DocumentAction, FontWeight, IconKind, NativeAction, Role, UiAction,
};
use roger_kit::label;
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{artifact_download_path, OrchArtifact};
use roger_state::logic::threads::artifact_save::{
    artifact_save_source, can_copy_artifact_image, can_open_artifact_file,
};

pub fn copy_content(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    super::editing::bar_button(
        ctx,
        "artifact-copy",
        "",
        Some(IconKind::Copy),
        super::editing::BarButtonTone::Default,
        false,
        action(DocumentAction::Copy(artifact.id.clone())),
    )
    .with_label("Copy content")
    .with_tooltip("Copy")
}

fn xs_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    icon: IconKind,
    secondary: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let (bg, border, fg) = if secondary {
        if hovered {
            (
                tokens.bg_surface_active,
                tokens.border_strong,
                tokens.text_strong,
            )
        } else {
            (
                tokens.bg_surface_hover,
                tokens.border_medium,
                tokens.text_primary,
            )
        }
    } else if hovered {
        (
            tokens.bg_surface_hover,
            Color::TRANSPARENT,
            tokens.text_primary,
        )
    } else {
        (Color::TRANSPARENT, Color::TRANSPARENT, tokens.text_secondary)
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 12.0))
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg))
}

pub fn file_actions(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Vec<Element> {
    let id = &artifact.id;
    let mut actions = Vec::new();
    if can_copy_artifact_image(artifact) {
        let copy = NativeAction::CopyImage {
            url: artifact_download_path(id),
        };
        actions.push(
            xs_button(
                ctx,
                "artifact-copy-image",
                "Copy image",
                IconKind::Copy,
                false,
                UiAction::Native(copy),
            )
            .with_tooltip("Copy image"),
        );
    }
    let remote = artifact
        .content
        .as_deref()
        .map(str::trim)
        .filter(|_| artifact.kind == "image")
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"));
    if let Some(path) = ctx.state.artifact_disk_path(id) {
        if can_open_artifact_file(path) {
            actions.push(
                icon_button(
                    ctx,
                    "artifact-open-file",
                    "Open externally",
                    IconKind::ExternalLink,
                    action(DocumentAction::OpenExternally(id.clone())),
                )
                .with_tooltip("Open externally"),
            );
        }
        let reveal = if cfg!(target_os = "macos") {
            "Reveal in Finder"
        } else {
            "Show in folder"
        };
        actions.push(
            icon_button(
                ctx,
                "artifact-reveal",
                reveal,
                IconKind::FolderOpen,
                action(DocumentAction::Reveal(id.clone())),
            )
            .with_tooltip(reveal),
        );
    } else if let Some(url) = remote {
        actions.push(
            icon_button(
                ctx,
                "artifact-open-url",
                "Open in browser",
                IconKind::ExternalLink,
                UiAction::Native(NativeAction::OpenExternal(url.to_string())),
            )
            .with_tooltip("Open in browser"),
        );
    }
    if artifact_save_source(artifact).is_some() {
        actions.push(
            xs_button(
                ctx,
                "artifact-save-file",
                "Save",
                IconKind::Download,
                true,
                action(DocumentAction::SaveToDisk(id.clone())),
            )
            .with_tooltip("Save to disk"),
        );
    }
    actions
}
