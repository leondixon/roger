use crate::features::widgets::{empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, Edges, FileBackdrop, FilesAction, FontKind, FontWeight, IconKind,
    ImageZoom, NativeAction, ObjectFit, RichText, Role, ScrollAxis, ShellAction, Size, TextAlign,
    TextSpan, TextStyle, UiAction, WebAuth, WebContent,
};
use roger_kit::{
    badge, mono_line, pannable, scroll_area, scroll_axis, ButtonVariant, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    artifact_download_path, artifact_media_path, ArtifactCommand, Attachment, OrchArtifact,
    OrchTask,
};
use roger_state::features::artifacts::video_surface;
use roger_state::logic::threads::video::inline_video_src;

pub(super) struct PictureSpec<'a> {
    pub prefix: &'a str,
    pub source: &'a str,
    pub name: &'a str,
    pub mime: &'a str,
    pub attachment_id: &'a str,
    pub image_label: String,
    pub copy_url: Option<&'a str>,
    pub rounded: bool,
    pub avail_w: f32,
    pub avail_h: f32,
}

pub(super) fn picture(ctx: &RenderCtx<'_>, spec: &PictureSpec<'_>) -> Element {
    let tokens = ctx.tokens;
    let files = &ctx.state.features.files;
    let backdrop = files.backdrop;
    let natural = files.image_size(spec.source);
    let zoom = files.zoom;
    let prefix = spec.prefix;
    let lightbox = ShellAction::OpenLightbox {
        images: vec![Attachment {
            id: spec.attachment_id.to_string(),
            filename: spec.name.to_string(),
            original_name: spec.name.to_string(),
            mime: spec.mime.to_string(),
            url: spec.source.to_string(),
            is_image: true,
            ..Default::default()
        }],
        index: 0,
    };
    let mut controls = Element::row(Role::Region)
        .with_label("Image controls")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .padding(Edges::new(12.0, 16.0, 12.0, 20.0))
                .gap(12.0)
                .align(Align::Center)
                .wrapping(),
        );
    let step = |suffix: &str,
                text: &str,
                icon: Option<IconKind>,
                name: &str,
                to: ImageZoom,
                pressed: bool| {
        let variant = if pressed {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        };
        small_button(
            ctx,
            &format!("{prefix}-{suffix}"),
            text,
            variant,
            icon,
            FilesAction::Zoom(to).into(),
        )
        .with_label(name)
        .with_selected(pressed)
        .with_tooltip(name.to_string())
    };
    let level = zoom.map_or_else(|| "Fit".to_string(), |percent| format!("{percent}%"));
    controls = controls
        .child(step(
            "zoom-out",
            "",
            Some(IconKind::ZoomOut),
            "Zoom out",
            ImageZoom::Out,
            false,
        ))
        .child(
            text_line(level, tokens.size_xs, tokens.text_secondary)
                .with_test_id(format!("{prefix}-zoom-level")),
        )
        .child(step(
            "zoom-in",
            "",
            Some(IconKind::ZoomIn),
            "Zoom in",
            ImageZoom::In,
            false,
        ))
        .child(step(
            "zoom-fit",
            "Fit",
            Some(IconKind::Maximize),
            "Fit image to panel",
            ImageZoom::Fit,
            zoom.is_none(),
        ))
        .child(step(
            "zoom-actual",
            "100%",
            Some(IconKind::Scan),
            "Actual pixel size (100%)",
            ImageZoom::Actual,
            zoom == Some(100),
        ));
    for (suffix, text, choice) in [
        ("backdrop-dark", "Dark", FileBackdrop::Dark),
        ("backdrop-light", "Light", FileBackdrop::Light),
    ] {
        let active = backdrop == choice;
        let next = if active { FileBackdrop::Theme } else { choice };
        let variant = if active {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        };
        controls = controls.child(
            small_button(
                ctx,
                &format!("{prefix}-{suffix}"),
                text,
                variant,
                None,
                FilesAction::SetBackdrop(next).into(),
            )
            .with_selected(active)
            .with_tooltip(format!("{text} background")),
        );
    }
    controls = controls.child(roger_kit::spacer());
    if let Some(natural) = natural {
        let dimensions = format!("{} × {}", natural.width, natural.height);
        controls = controls.child(
            badge(dimensions, Tone::Muted, tokens).with_test_id(format!("{prefix}-dimensions")),
        );
    }
    if let Some(copy_url) = spec.copy_url {
        let copy = NativeAction::CopyImage {
            url: copy_url.to_string(),
        };
        controls = controls.child(
            small_button(
                ctx,
                &format!("{prefix}-copy-image"),
                "Copy",
                ButtonVariant::Ghost,
                Some(IconKind::Copy),
                UiAction::Native(copy),
            )
            .with_label("Copy image"),
        );
    }
    controls = controls.child(
        small_button(
            ctx,
            &format!("{prefix}-fullscreen"),
            "Fullscreen",
            ButtonVariant::Ghost,
            Some(IconKind::Maximize2),
            lightbox.clone().into(),
        )
        .with_label("Open image fullscreen"),
    );

    let stage = match (natural, zoom) {
        (Some(natural), Some(percent)) => zoomed_picture(ctx, spec, natural, percent),
        (Some(natural), None) => {
            let fit = (spec.avail_w / natural.width.max(1.0))
                .min(spec.avail_h / natural.height.max(1.0))
                .min(1.0);
            let shown = Size::new(
                (natural.width * fit).round().max(1.0),
                (natural.height * fit).round().max(1.0),
            );
            let mut image = Element::image(spec.source, shown, ObjectFit::Contain)
                .with_test_id(format!("{prefix}-image"))
                .with_label(spec.image_label.clone())
                .with_style(
                    LayoutStyle::default()
                        .w(shown.width)
                        .h(shown.height)
                        .shrink(0.0),
                )
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_action(lightbox.into());
            if spec.rounded {
                image = image.with_radius(tokens.radius_sm);
            }
            Element::column(Role::Region)
                .with_test_id(format!("{prefix}-stage"))
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .w_full()
                        .min_h(0.0)
                        .padding(Edges::all(16.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .clip(),
                )
                .child(image)
        }
        (None, _) => {
            let mut image = Element::image(spec.source, Size::new(1.0, 1.0), ObjectFit::Contain)
                .with_test_id(format!("{prefix}-image"))
                .with_label(spec.image_label.clone())
                .with_style(LayoutStyle::default().w(1.0).h(1.0).shrink(0.0))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_action(lightbox.into());
            if spec.rounded {
                image = image.with_radius(tokens.radius_sm);
            }
            Element::column(Role::Region)
                .with_test_id(format!("{prefix}-stage"))
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .w_full()
                        .min_h(0.0)
                        .padding(Edges::all(16.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .clip(),
                )
                .child(image)
        }
    };
    let background = match backdrop {
        FileBackdrop::Theme => tokens.bg_surface,
        FileBackdrop::Dark => Color::BLACK,
        FileBackdrop::Light => Color::WHITE,
    };
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .child(controls)
        .child(stage.with_background(background))
}

fn zoomed_picture(
    ctx: &RenderCtx<'_>,
    spec: &PictureSpec<'_>,
    natural: Size,
    percent: u16,
) -> Element {
    let prefix = spec.prefix;
    let stage_id = format!("{prefix}-stage");
    let scale = f32::from(percent) / 100.0;
    let (width, height) = (
        (natural.width * scale).round(),
        (natural.height * scale).round(),
    );
    let mut image = Element::image(spec.source, natural, ObjectFit::Contain)
        .with_test_id(format!("{prefix}-image"))
        .with_label(spec.image_label.clone())
        .with_style(LayoutStyle::default().w(width).h(height).shrink(0.0));
    if spec.rounded {
        image = image.with_radius(ctx.tokens.radius_sm);
    }
    let mut sheet = Element::column(Role::Region)
        .with_test_id(format!("{prefix}-sheet"))
        .with_style(
            LayoutStyle::column()
                .w(width + 32.0)
                .h(height + 32.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(image);
    sheet.style.min_width = Dim::Percent(100.0);
    sheet.style.min_height = Dim::Percent(100.0);
    let area = scroll_area(ctx.ui, &stage_id, ctx.tokens).child(pannable(sheet, &stage_id));
    let mut area = scroll_axis(area, ScrollAxis::Both);
    area.style.flex_grow = 1.0;
    area.style.width = Dim::Percent(100.0);
    area.style.min_height = Dim::Px(0.0);
    area
}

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
    stage(&label)
        .with_background(Color::rgb(12.0 / 255.0, 13.0 / 255.0, 16.0 / 255.0))
        .child(player)
}

pub fn image(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    has_version_tabs: bool,
) -> Element {
    let inline = artifact
        .content
        .as_deref()
        .map(str::trim)
        .filter(|content| {
            content.starts_with("data:")
                || content.starts_with("http://")
                || content.starts_with("https://")
        });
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
    let relations_h = if crate::features::status_chips::relations_strip(ctx, task, true).is_some() {
        32.0
    } else {
        0.0
    };
    let versions_h = if has_version_tabs { 32.0 } else { 0.0 };
    let avail_w = (ctx.viewport.width - rail_w - side_w - 32.0).max(1.0);
    let avail_h =
        (ctx.viewport.height - 44.0 - relations_h - versions_h - 50.0 - 32.0).max(1.0);
    picture(
        ctx,
        &PictureSpec {
            prefix: "artifact",
            source: &source,
            name: &artifact.title,
            mime: "image/png",
            attachment_id: &artifact.id,
            image_label: artifact.title.clone(),
            copy_url: None,
            rounded: true,
            avail_w,
            avail_h,
        },
    )
}

pub fn link(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let path = artifact.path.as_deref().unwrap_or("");
    let safe = path.starts_with("https://") || path.starts_with("http://");
    let mut rows = Vec::new();
    if safe {
        let style = TextStyle {
            font: FontKind::Sans,
            size: tokens.size_xs,
            weight: FontWeight::Regular,
            line_height: 1.4,
            color: tokens.accent_text,
            align: TextAlign::Left,
            wrap: true,
        };
        let mut span = TextSpan::new(path, &style);
        span.underline = true;
        rows.push(
            Element::row(Role::Button)
                .with_test_id("artifact-url")
                .with_label(path)
                .with_style(
                    LayoutStyle::row()
                        .gap(6.0)
                        .min_w(0.0)
                        .max_w_full()
                        .shrink(1.0)
                        .align(Align::Center),
                )
                .with_action(UiAction::Native(NativeAction::OpenExternal(
                    path.to_string(),
                )))
                .with_focusable(true)
                .with_focused(ctx.is_focused("artifact-url"))
                .with_cursor(CursorKind::Pointer)
                .child(Element::icon(IconKind::ExternalLink, tokens.accent_text, 12.0))
                .child(
                    Element::rich_text(RichText::new(&style, vec![span]))
                        .with_style(LayoutStyle::default().min_w(0.0).max_w_full().shrink(1.0)),
                ),
        );
    } else if !path.is_empty() {
        rows.push(mono_line(path, tokens.size_xs, tokens.text_muted));
    }
    if let Some(content) = artifact.content.as_deref().filter(|c| !c.is_empty()) {
        let key = format!("orch-art-{}", artifact.id);
        rows.push(super::markdown(ctx, task, key, content));
    }
    let inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .max_w(860.0)
                .shrink(0.0)
                .padding(Edges::new(28.0, 36.0, 44.0, 36.0))
                .gap(12.0)
                .align(Align::Start),
        )
        .children(rows);
    let mut area = scroll_area(ctx.ui, "artifact-link", tokens).child(inner);
    area.style.flex_grow = 1.0;
    area.style.width = roger_layout::Dim::Percent(100.0);
    area.style.align_items = Align::Center;
    Element::column(Role::Region)
        .with_label(artifact.title.clone())
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .child(area)
}
