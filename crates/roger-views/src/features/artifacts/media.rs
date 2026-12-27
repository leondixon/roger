use crate::features::widgets::{empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    CursorKind, Edges, IconKind, NativeAction, ObjectFit, Role, ShellAction, Size, UiAction,
    WebAuth, WebContent,
};
use roger_kit::{scroll_area, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    artifact_download_path, artifact_media_path, ArtifactCommand, Attachment, OrchArtifact,
    OrchTask,
};
use roger_state::features::artifacts::video_surface;
use roger_state::logic::threads::video::inline_video_src;

fn stage(label: &str) -> Element {
    Element::column(Role::Region)
        .with_label(label.to_string())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::all(16.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
}

pub fn video(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let (url, auth) = match inline_video_src(artifact) {
        Some(data) => (data.to_string(), WebAuth::None),
        None => (
            format!(
                "{}{}",
                ctx.state.backend_url.trim_end_matches('/'),
                artifact_media_path(&artifact.id)
            ),
            WebAuth::Backend,
        ),
    };
    let surface = video_surface(&artifact.id);
    let page = ctx.state.native.web.get(&surface);
    let failed = page.is_some_and(|page| page.error.is_some())
        || ctx
            .state
            .features
            .artifacts
            .failed_videos
            .contains(&artifact.id);
    let label = format!("Video player for {}", artifact.title);
    if failed {
        return empty_state(
            ctx,
            "artifact-video-failed",
            "This video can’t be played here",
            "The file may be missing or use an unsupported format. Use the actions above to save it or open it in another app.",
            vec![small_button(
                ctx,
                "artifact-video-save",
                "Save",
                ButtonVariant::Secondary,
                None,
                UiAction::Native(NativeAction::SaveAttachment {
                    url: artifact_download_path(&artifact.id),
                    filename: None,
                }),
            )],
        );
    }
    let mut player = Element::web(
        surface,
        WebContent::Media {
            url,
            title: artifact.title.clone(),
            auth,
        },
    )
    .with_label(label.clone());
    player.style.flex_grow = 1.0;
    player.style.width = roger_layout::Dim::Percent(100.0);
    stage(&label).child(player)
}

pub fn image(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let inline = artifact
        .content
        .as_deref()
        .map(str::trim)
        .filter(|content| content.starts_with("data:"));
    let load = ArtifactCommand::Content {
        artifact_id: artifact.id.clone(),
    };
    if inline.is_none() && ctx.state.load_error(load).is_some() {
        return empty_state(
            ctx,
            "artifact-image-failed",
            "This image can’t be shown",
            "The file may have been removed, for example with a cleaned-up worktree. Ask the thread to capture it again.",
            Vec::new(),
        );
    }
    let source = match (inline, &artifact.path) {
        (Some(data), _) => data.to_string(),
        (None, Some(_)) => artifact_media_path(&artifact.id),
        (None, None) => {
            return empty_state(
                ctx,
                "artifact-image-missing",
                "This screenshot artifact has no image source.",
                "",
                Vec::new(),
            )
        }
    };
    let attachment = Attachment {
        id: artifact.id.clone(),
        filename: artifact.title.clone(),
        original_name: artifact.title.clone(),
        mime: "image/png".into(),
        url: source.clone(),
        ..Default::default()
    };
    let shown = match ctx.state.features.files.image_size(&source) {
        Some(natural) => {
            let rail_w = if ctx.state.features.artifacts.rail {
                284.0
            } else {
                0.0
            };
            let side_w = if ctx.state.shown_side_chat(&artifact.id).is_some() {
                (ctx.viewport.width * 0.38).clamp(350.0, 450.0)
            } else {
                0.0
            };
            let avail_w = (ctx.viewport.width - rail_w - side_w - 32.0).max(1.0);
            let avail_h = (ctx.viewport.height - 44.0 - 78.0 - 32.0).max(1.0);
            let fit = (avail_w / natural.width.max(1.0))
                .min(avail_h / natural.height.max(1.0))
                .min(1.0);
            Size::new(
                (natural.width * fit).round().max(1.0),
                (natural.height * fit).round().max(1.0),
            )
        }
        None => Size::new(1.0, 1.0),
    };
    let picture = Element::image(source, shown, ObjectFit::Contain)
        .with_test_id("artifact-image")
        .with_label(artifact.title.clone())
        .with_radius(ctx.tokens.radius_sm)
        .with_style(
            LayoutStyle::default()
                .w(shown.width)
                .h(shown.height)
                .shrink(0.0),
        )
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(
            ShellAction::OpenLightbox {
                images: vec![attachment],
                index: 0,
            }
            .into(),
        );
    stage(&artifact.title).child(picture)
}

pub fn link(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let path = artifact.path.as_deref().unwrap_or("");
    let safe = path.starts_with("https://") || path.starts_with("http://");
    let mut rows = Vec::new();
    if safe {
        rows.push(small_button(
            ctx,
            "artifact-url",
            path,
            ButtonVariant::Secondary,
            Some(IconKind::ExternalLink),
            UiAction::Native(NativeAction::OpenExternal(path.to_string())),
        ));
    } else if !path.is_empty() {
        rows.push(text_line(path, tokens.size_sm, tokens.text_muted));
    }
    if let Some(content) = artifact.content.as_deref().filter(|c| !c.is_empty()) {
        let key = format!("orch-art-{}", artifact.id);
        rows.push(super::markdown(ctx, task, key, content));
    }
    let mut area = scroll_area(ctx.ui, "artifact-link", tokens).children(rows);
    area.style.flex_grow = 1.0;
    Element::column(Role::Region)
        .with_label(artifact.title.clone())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::xy(20.0, 12.0))
                .clip(),
        )
        .child(area)
}
