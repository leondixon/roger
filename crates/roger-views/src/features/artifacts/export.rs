use super::editing::action;
use crate::features::widgets::{icon_button, small_button};
use crate::main_view::RenderCtx;
use roger_core::{DocumentAction, IconKind, NativeAction, UiAction};
use roger_kit::ButtonVariant;
use roger_layout::Element;
use roger_protocol::{artifact_download_path, OrchArtifact};
use roger_state::logic::threads::artifact_save::{
    artifact_save_source, can_copy_artifact_image, can_open_artifact_file,
};

pub fn copy_content(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    super::editing::bar_button(
        ctx,
        "artifact-copy",
        "",
        Some(IconKind::Layers),
        super::editing::BarButtonTone::Default,
        false,
        action(DocumentAction::Copy(artifact.id.clone())),
    )
    .with_label("Copy content")
    .with_tooltip("Copy")
}

pub fn file_actions(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Vec<Element> {
    let id = &artifact.id;
    let mut actions = Vec::new();
    if can_copy_artifact_image(artifact) {
        let copy = NativeAction::CopyImage {
            url: artifact_download_path(id),
        };
        actions.push(small_button(
            ctx,
            "artifact-copy-image",
            "Copy image",
            ButtonVariant::Ghost,
            None,
            UiAction::Native(copy),
        ));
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
                IconKind::Folder,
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
        let mut save = small_button(
            ctx,
            "artifact-save-file",
            "Save",
            ButtonVariant::Secondary,
            None,
            action(DocumentAction::SaveToDisk(id.clone())),
        )
        .with_tooltip("Save to disk");
        save.radii = roger_core::CornerRadii::all(ctx.tokens.radius_sm);
        actions.push(save);
    }
    actions
}
