use super::lines;
use crate::features::widgets::{banner, empty_state, loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, Color, DocumentsAction, Edges, FileBackdrop, FileCopy, FilesAction,
    FontKind, FontWeight, IconKind, ImageZoom, MdEvent, NativeAction, ObjectFit, Role, ScrollAxis, Selectable,
    ShellAction, Size, TextAlign, TextStyle, UiAction, WebAuth, WebContent,
};
use roger_kit::{
    badge, label, pannable, rich::MarkdownView, scroll_area, scroll_axis, text_field, virtual_list,
    ButtonVariant, FieldProps, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    chat_file_path, task_image_path, Attachment, ChatCommand, FileViewerContent, OrchTask,
    ReviewCommand,
};
use roger_state::features::files::{is_markdown_path, CSV_FILTER_FIELD, FILE_LINES};
use roger_state::features::inspector::OpenFile;
use roger_state::logic::integrations::file_target::{is_image_path, resolve_doc_relative_path};
use roger_state::logic::integrations::file_viewer::{format_file_size, CsvTable, JsonView};
use roger_state::logic::threads::age::format_full_timestamp;
use roger_text::highlight::Language;
use roger_text::md::{ImageKeys, MdOptions};

const HIGHLIGHT_MAX_LINES: usize = 4_000;
const ROW_NUMBER_WIDTH: f32 = 56.0;
const TABLE_ROW: f32 = 28.0;

pub fn build(ctx: &RenderCtx<'_>, task: Option<&OrchTask>, open: &OpenFile) -> Element {
    let view = Element::column(Role::Region)
        .with_test_id("file-view")
        .with_label(open.path.clone())
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .with_background(ctx.tokens.bg_chat);
    match &open.task_id {
        Some(task_id) => view.children(thread_file(ctx, task, open, task_id)),
        None => view.children(chat_file(ctx, open)),
    }
}

fn failed(ctx: &RenderCtx<'_>, path: &str, message: &str) -> Element {
    let retry = small_button(
        ctx,
        "file-retry",
        "Retry",
        ButtonVariant::Secondary,
        None,
        FilesAction::Retry.into(),
    );
    let mut pad = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full())
        .child(banner(
            ctx,
            "file-error",
            Tone::Danger,
            path,
            message,
            vec![retry],
        ));
    pad.style.padding = Edges::xy(20.0, 16.0);
    pad
}

fn pending(ctx: &RenderCtx<'_>, path: &str, error: Option<&str>) -> Element {
    match error {
        Some(error) => failed(ctx, path, error),
        None => loading(ctx, "file-loading", "Loading file"),
    }
}

fn thread_file(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    open: &OpenFile,
    task_id: &str,
) -> Vec<Element> {
    if is_image_path(&open.path) {
        let source = task_image_path(task_id, &open.path);
        return vec![picture(ctx, &source, &open.path, None)];
    }
    let Some(file) = &open.file else {
        let command = ReviewCommand::ReadFile {
            task_id: task_id.to_string(),
            path: open.path.clone(),
        };
        return vec![pending(ctx, &open.path, ctx.state.load_error(command))];
    };
    let Some(content) = file.content.as_deref().filter(|c| !c.contains('\0')) else {
        return vec![failed(
            ctx,
            &open.path,
            "This file can’t be previewed here.",
        )];
    };
    let document = &file.display_path;
    let image = |image: &str| {
        let path = resolve_doc_relative_path(document, image);
        Some(task_image_path(task_id, &path))
    };
    let shown = Source {
        path: document,
        content,
        truncated: file.truncated,
        markdown: is_markdown_path(&open.path),
        image: &image,
    };
    text(ctx, task, open, shown)
}

struct Source<'a> {
    path: &'a str,
    content: &'a str,
    truncated: bool,
    markdown: bool,
    image: &'a ImageKeys<'a>,
}

fn chat_file(ctx: &RenderCtx<'_>, open: &OpenFile) -> Vec<Element> {
    let files = &ctx.state.features.files;
    if let Some(message) = &files.unavailable {
        return vec![failed(ctx, &open.path, message)];
    }
    let Some(file) = &files.content else {
        let chat = ctx.state.chat.as_ref();
        let command = ChatCommand::ReadFile {
            chat_id: chat.map(|chat| chat.id.clone()).unwrap_or_default(),
            path: open.path.clone(),
        };
        return vec![pending(ctx, &open.path, ctx.state.load_error(command))];
    };
    let textual = open.line.is_some()
        || file.is_markdown
        || matches!(file.viewer_kind.as_str(), "code" | "text");
    let Some(content) = file.content.as_deref().filter(|_| textual) else {
        return vec![path_line(ctx, &file.display_path), rich(ctx, file)];
    };
    let chat_id = ctx.state.chat.as_ref().map_or("", |chat| chat.id.as_str());
    let image = |image: &str| Some(chat_file_path(chat_id, image, false, Some(&file.path)));
    let shown = Source {
        path: &file.display_path,
        content,
        truncated: file.truncated,
        markdown: file.is_markdown,
        image: &image,
    };
    text(ctx, None, open, shown)
}

fn bar() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_h(36.0)
            .shrink(0.0)
            .px(12.0)
            .gap(8.0)
            .align(Align::Center),
    )
}

fn path_line(ctx: &RenderCtx<'_>, path: &str) -> Element {
    let tokens = ctx.tokens;
    bar().child(
        text_line(path, tokens.size_xs, tokens.text_muted)
            .with_test_id("file-path")
            .with_tooltip(path),
    )
}

fn copy_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    name: &str,
    key: &str,
    what: FileCopy,
) -> Element {
    let copied = ctx.state.is_copied(key);
    small_button(
        ctx,
        test_id,
        if copied { "Copied" } else { text },
        ButtonVariant::Ghost,
        Some(if copied {
            IconKind::Check
        } else {
            IconKind::Copy
        }),
        FilesAction::Copy(what).into(),
    )
    .with_label(name)
}

fn note(ctx: &RenderCtx<'_>, test_id: &str, text: String) -> Element {
    let tokens = ctx.tokens;
    bar()
        .with_test_id(test_id)
        .with_label(text.clone())
        .child(text_line(text, tokens.size_xs, tokens.text_muted))
}

fn text(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    open: &OpenFile,
    source: Source<'_>,
) -> Vec<Element> {
    let Source {
        path,
        content,
        truncated,
        markdown,
        image,
    } = source;
    let mut head = path_line(ctx, path).child(roger_kit::spacer());
    head = head.child(copy_button(
        ctx,
        "file-copy",
        "Copy",
        "Copy file",
        "file-content",
        FileCopy::Content,
    ));
    let mut parts = vec![head];
    if truncated {
        let notice = "Preview truncated to the first section of the file.";
        parts.push(note(ctx, "file-truncated", notice.to_string()));
    }
    if markdown && open.line.is_none() {
        parts.push(markdown_body(ctx, task, path, content, image));
        return parts;
    }
    let lines: Vec<&str> = content.split('\n').collect();
    let marked = open.line.map(|first| {
        let last = open.line_end.unwrap_or(first).max(first);
        (first as usize, last as usize)
    });
    parts.push(lines::list(
        ctx,
        lines::Code {
            list: FILE_LINES,
            row: "file-line",
            label: format!("Source of {path}"),
            numbered: true,
            language: Language::from_path(path).filter(|_| lines.len() <= HIGHLIGHT_MAX_LINES),
            marked,
        },
        &lines,
    ));
    parts
}

fn markdown_body(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    path: &str,
    source: &str,
    image: &ImageKeys<'_>,
) -> Element {
    let key = format!("file-md:{path}");
    let view = ctx.state.features.documents.view(&key);
    let events = |event: MdEvent| {
        Some(
            DocumentsAction::Event {
                document: key.clone(),
                task_id: task.map(|task| task.id.clone()),
                event,
            }
            .into(),
        )
    };
    let markdown = MarkdownView {
        events: Some(&events),
        state: Some(&view),
        size: ctx.tokens.size_md,
        options: MdOptions {
            resolve_image: Some(image),
            ..Default::default()
        },
        ..MarkdownView::new(&key)
    };
    let mut area =
        scroll_area(ctx.ui, "file-markdown", ctx.tokens).child(markdown.view(source, ctx.tokens));
    area.style.flex_grow = 1.0;
    area.style.width = Dim::Percent(100.0);
    area.style.padding = Edges::xy(20.0, 8.0);
    area.selection_region("file-markdown")
}

fn rich(ctx: &RenderCtx<'_>, file: &FileViewerContent) -> Element {
    let files = &ctx.state.features.files;
    match file.viewer_kind.as_str() {
        "image" | "svg" => picture(ctx, &file.raw_url, &file.name, Some(file)),
        "html" => match &file.content {
            Some(html) => page(ctx, file, html),
            None => binary(ctx, file, NO_PREVIEW),
        },
        "pdf" => pdf(ctx, file),
        "video" | "audio" => media(ctx, file),
        "csv" => match &files.table {
            Some(table) => csv(ctx, file, table),
            None => binary(ctx, file, NO_PREVIEW),
        },
        "json" => match &files.json {
            Some(json) => json_view(ctx, file, json),
            None => binary(ctx, file, NO_PREVIEW),
        },
        "font" => binary(ctx, file, "Font preview isn’t available here."),
        _ => binary(ctx, file, NO_PREVIEW),
    }
}

const NO_PREVIEW: &str = "Binary file — inline preview isn't available for this format.";

fn fill() -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
}

fn picture(
    ctx: &RenderCtx<'_>,
    source: &str,
    name: &str,
    file: Option<&FileViewerContent>,
) -> Element {
    let tokens = ctx.tokens;
    let backdrop = ctx.state.features.files.backdrop;
    let lightbox = ShellAction::OpenLightbox {
        images: vec![Attachment {
            id: source.to_string(),
            filename: name.to_string(),
            original_name: name.to_string(),
            mime: file.map_or_else(|| "image/png".to_string(), |file| file.mime.clone()),
            url: source.to_string(),
            is_image: true,
            ..Default::default()
        }],
        index: 0,
    };
    let files = &ctx.state.features.files;
    let natural = files.image_size(source);
    let zoom = files.zoom;
    let mut controls = bar().with_label("Image controls");
    let step = |test_id: &str, text: &str, icon: Option<IconKind>, name: &str, to: ImageZoom, pressed: bool| {
        let variant = if pressed {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        };
        small_button(
            ctx,
            test_id,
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
        .child(step("file-zoom-out", "", Some(IconKind::ZoomOut), "Zoom out", ImageZoom::Out, false))
        .child(
            text_line(level, tokens.size_xs, tokens.text_secondary)
                .with_test_id("file-zoom-level"),
        )
        .child(step("file-zoom-in", "", Some(IconKind::ZoomIn), "Zoom in", ImageZoom::In, false))
        .child(step(
            "file-zoom-fit",
            "Fit",
            Some(IconKind::Maximize),
            "Fit image to panel",
            ImageZoom::Fit,
            zoom.is_none(),
        ))
        .child(step(
            "file-zoom-actual",
            "100%",
            Some(IconKind::Scan),
            "Actual pixel size (100%)",
            ImageZoom::Actual,
            zoom == Some(100),
        ));
    for (test_id, text, choice) in [
        ("file-backdrop-dark", "Dark", FileBackdrop::Dark),
        ("file-backdrop-light", "Light", FileBackdrop::Light),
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
                test_id,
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
        controls = controls.child(badge(dimensions, Tone::Muted, tokens).with_test_id("file-dimensions"));
    }
    if file.is_some_and(|file| file.viewer_kind == "image") {
        let copy = NativeAction::CopyImage {
            url: source.to_string(),
        };
        controls = controls.child(
            small_button(
                ctx,
                "file-copy-image",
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
            "file-fullscreen",
            "Fullscreen",
            ButtonVariant::Ghost,
            Some(IconKind::Maximize2),
            lightbox.clone().into(),
        )
        .with_label("Open image fullscreen"),
    );
    let stage = match (natural, zoom) {
        (Some(natural), Some(percent)) => zoomed(ctx, source, name, natural, percent),
        (Some(natural), None) => {
            let avail_w = (ctx.viewport.width - 32.0).max(1.0);
            let avail_h = (ctx.viewport.height - 160.0).max(1.0);
            let fit = (avail_w / natural.width.max(1.0))
                .min(avail_h / natural.height.max(1.0))
                .min(1.0);
            let shown = Size::new(
                (natural.width * fit).round().max(1.0),
                (natural.height * fit).round().max(1.0),
            );
            let image = Element::image(source, shown, ObjectFit::Contain)
                .with_test_id("file-image")
                .with_label(format!("Image preview of {name}"))
                .with_style(
                    LayoutStyle::default()
                        .w(shown.width)
                        .h(shown.height)
                        .shrink(0.0),
                )
                .with_focusable(true)
                .with_action(lightbox.into());
            Element::column(Role::Region)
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
            let image = Element::image(source, Size::new(1.0, 1.0), ObjectFit::Contain)
                .with_test_id("file-image")
                .with_label(format!("Image preview of {name}"))
                .with_style(LayoutStyle::default().w(1.0).h(1.0).shrink(0.0))
                .with_focusable(true)
                .with_action(lightbox.into());
            Element::column(Role::Region)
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
    fill()
        .child(controls)
        .child(stage.with_background(background))
}

fn zoomed(ctx: &RenderCtx<'_>, source: &str, name: &str, natural: Size, percent: u16) -> Element {
    let scale = f32::from(percent) / 100.0;
    let (width, height) = (
        (natural.width * scale).round(),
        (natural.height * scale).round(),
    );
    let image = Element::image(source, natural, ObjectFit::Contain)
        .with_test_id("file-image")
        .with_label(format!("Image preview of {name}"))
        .with_style(LayoutStyle::default().w(width).h(height).shrink(0.0));
    let mut sheet = Element::column(Role::Region)
        .with_test_id("file-sheet")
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
    let area = scroll_area(ctx.ui, "file-stage", ctx.tokens).child(pannable(sheet, "file-stage"));
    let mut area = scroll_axis(area, ScrollAxis::Both);
    area.style.flex_grow = 1.0;
    area.style.width = Dim::Percent(100.0);
    area
}

fn backend_url(ctx: &RenderCtx<'_>, path: &str) -> String {
    format!("{}{path}", ctx.state.backend_url.trim_end_matches('/'))
}

fn web(id: String, content: WebContent, name: String) -> Element {
    let mut page = Element::web(id, content).with_label(name);
    page.style.flex_grow = 1.0;
    page.style.width = Dim::Percent(100.0);
    page.style.min_height = Dim::Px(0.0);
    page
}

fn open_externally(ctx: &RenderCtx<'_>, file: &FileViewerContent, text: &str) -> Element {
    small_button(
        ctx,
        "file-open",
        text,
        ButtonVariant::Secondary,
        Some(IconKind::ExternalLink),
        UiAction::Native(NativeAction::OpenPath(file.resolved_path.clone())),
    )
}

// why: a file may hold a hostile script, so it runs in an opaque origin without the token or a network.
fn page(ctx: &RenderCtx<'_>, file: &FileViewerContent, html: &str) -> Element {
    let tokens = ctx.tokens;
    let reloads = ctx.state.features.files.reloads;
    let notice = bar()
        .child(text_line(
            "Interactive HTML preview · isolated sandbox",
            tokens.size_xs,
            tokens.text_muted,
        ))
        .child(roger_kit::spacer())
        .child(
            small_button(
                ctx,
                "file-reload",
                "Reload",
                ButtonVariant::Ghost,
                Some(IconKind::Refresh),
                FilesAction::ReloadPreview.into(),
            )
            .with_tooltip("Reload HTML preview"),
        )
        .child(open_externally(ctx, file, "External").with_tooltip("Open in system browser"));
    let mut parts = fill().child(notice);
    if file.truncated {
        let notice = "Preview truncated to the first section of the file.";
        parts = parts.child(note(ctx, "file-truncated", notice.to_string()));
    }
    parts.child(web(
        format!("file-html-{reloads}"),
        WebContent::Html {
            html: html.to_string(),
        },
        format!("HTML preview of {}", file.name),
    ))
}

fn pdf(ctx: &RenderCtx<'_>, file: &FileViewerContent) -> Element {
    let content = WebContent::Url {
        url: backend_url(ctx, &file.raw_url),
        auth: WebAuth::Backend,
    };
    let surface = "file-pdf".to_string();
    if page_failed(ctx, &surface) {
        return binary(ctx, file, "This PDF can’t be shown here.");
    }
    fill().child(web(
        surface,
        content,
        format!("PDF preview of {}", file.name),
    ))
}

fn page_failed(ctx: &RenderCtx<'_>, surface: &str) -> bool {
    let page = ctx.state.native.web.get(surface);
    page.is_some_and(|page| page.error.is_some())
}

fn media(ctx: &RenderCtx<'_>, file: &FileViewerContent) -> Element {
    let tokens = ctx.tokens;
    let video = file.viewer_kind == "video";
    let surface = "file-media".to_string();
    if page_failed(ctx, &surface) {
        return binary(ctx, file, "This format can’t be played here.");
    }
    let kind = if video { "Video" } else { "Audio" };
    let mut player = web(
        surface,
        WebContent::Media {
            url: backend_url(ctx, &file.raw_url),
            title: file.name.clone(),
            auth: WebAuth::Backend,
        },
        format!("{kind} player for {}", file.name),
    );
    if !video {
        player.style.flex_grow = 0.0;
        player.style.height = Dim::Px(140.0);
    }
    let chips = bar()
        .with_test_id("file-media-meta")
        .with_label(file.name.clone())
        .child(badge(file.mime.clone(), Tone::Muted, tokens))
        .child(badge(format_file_size(file.byte_size), Tone::Muted, tokens));
    let mut stage = fill().child(player).child(chips);
    if !video {
        stage.style.justify_content = Justify::Center;
    }
    stage
}

fn binary(ctx: &RenderCtx<'_>, file: &FileViewerContent, reason: &str) -> Element {
    let tokens = ctx.tokens;
    let mut facts = vec![
        ("Type", file.mime.clone()),
        (
            "Size",
            format!(
                "{} ({} bytes)",
                format_file_size(file.byte_size),
                file.byte_size
            ),
        ),
    ];
    if let Some(modified) = &file.modified_at {
        let at = format_full_timestamp(modified, ctx.state.utc_offset_minutes);
        facts.push(("Modified", at));
    }
    facts.push(("Path", file.display_path.clone()));
    if let Some(hash) = &file.content_hash {
        let short: String = hash.chars().take(16).collect();
        facts.push(("SHA-256", format!("{short}…")));
    }
    let download = NativeAction::SaveAttachment {
        url: format!("{}&download=1", file.raw_url),
        filename: Some(file.name.clone()),
    };
    let reveal = NativeAction::RevealInFinder(file.resolved_path.clone());
    let actions = roger_kit::hstack(8.0)
        .child(open_externally(ctx, file, "Open in default app"))
        .child(small_button(
            ctx,
            "file-reveal",
            "Show in Finder",
            ButtonVariant::Secondary,
            Some(IconKind::Folder),
            UiAction::Native(reveal),
        ))
        .child(small_button(
            ctx,
            "file-download",
            "Download",
            ButtonVariant::Secondary,
            None,
            UiAction::Native(download),
        ));
    let mut card = Element::column(Role::Region)
        .with_test_id("file-binary")
        .with_label(file.name.clone())
        .with_value(reason)
        .with_style(LayoutStyle::column().w(460.0).shrink(0.0).gap(10.0))
        .child(label(
            file.name.clone(),
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(wrapped(reason, tokens.size_sm, tokens.text_muted));
    for (name, value) in facts {
        let mut name = text_line(name, tokens.size_xs, tokens.text_muted);
        name.style.width = Dim::Px(80.0);
        name.style.flex_shrink = 0.0;
        let mut value = wrapped(value, tokens.size_xs, tokens.text_primary);
        value.style.flex_grow = 1.0;
        value.style.min_width = Dim::Px(0.0);
        card = card.child(
            Element::row(Role::ListItem)
                .with_style(LayoutStyle::row().w_full().gap(8.0))
                .child(name)
                .child(value),
        );
    }
    let mut stage = fill().child(card.child(actions));
    stage.style.align_items = Align::Center;
    stage.style.justify_content = Justify::Center;
    stage
}

fn csv(ctx: &RenderCtx<'_>, file: &FileViewerContent, table: &CsvTable) -> Element {
    let tokens = ctx.tokens;
    let files = &ctx.state.features.files;
    let mut filter = text_field(
        ctx.ui,
        CSV_FILTER_FIELD,
        FieldProps {
            value: Some(ctx.state.field_text(CSV_FILTER_FIELD)),
            placeholder: "Filter rows…",
            size: tokens.size_sm,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Filter table rows");
    filter.style.flex_grow = 1.0;
    let filter = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(220.0)
                .h(28.0)
                .shrink(0.0)
                .px(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(filter);
    let rows = if table.total_rows == 1 { "row" } else { "rows" };
    let matched = if files.filter.is_empty() {
        table.rows.len().to_string()
    } else {
        format!("{} of {}", files.shown_rows.len(), table.rows.len())
    };
    let count = format!("{matched} {rows} · {} cols", table.headers.len());
    let mut controls = bar().child(filter).child(
        badge(count.clone(), Tone::Muted, tokens)
            .with_test_id("file-csv-count")
            .with_label(count),
    );
    if files.sort.is_some() {
        controls = controls.child(
            small_button(
                ctx,
                "file-csv-reset",
                "Reset sort",
                ButtonVariant::Ghost,
                Some(IconKind::RotateCcw),
                FilesAction::ResetSort.into(),
            )
            .with_tooltip("Clear column sort"),
        );
    }
    let mut view = fill().child(controls);
    if table.is_truncated {
        let notice = format!(
            "Showing first {} of {} rows.",
            table.rows.len(),
            table.total_rows
        );
        view = view.child(note(ctx, "file-csv-truncated", notice));
    }
    if table.headers.is_empty() {
        return view.child(empty_state(
            ctx,
            "file-csv-empty",
            "This table is empty.",
            "",
            Vec::new(),
        ));
    }
    let width = ROW_NUMBER_WIDTH + files.column_widths.iter().sum::<f32>();
    let none = files.shown_rows.is_empty() && !files.filter.is_empty();
    let count = 1 + files.shown_rows.len() + usize::from(none);
    let list = virtual_list(
        ctx.ui,
        "file-csv",
        count,
        TABLE_ROW,
        tokens,
        |index| match index.checked_sub(1) {
            None => csv_header(ctx, table, width),
            Some(_) if none => note(
                ctx,
                "file-csv-no-match",
                format!("No rows match “{}”.", files.filter),
            ),
            Some(at) => csv_row(ctx, table, files.shown_rows[at], width),
        },
    );
    let mut list = scroll_axis(list, ScrollAxis::Both);
    list.style.flex_grow = 1.0;
    view.child(
        list.with_label(format!("Table view of {}", file.name))
            .selection_region("file-csv"),
    )
}

fn table_row(width: f32) -> Element {
    Element::row(Role::ListItem).with_style(
        LayoutStyle::row()
            .w(width)
            .h(TABLE_ROW)
            .shrink(0.0)
            .align(Align::Center),
    )
}

fn column(ctx: &RenderCtx<'_>, index: usize) -> f32 {
    let widths = &ctx.state.features.files.column_widths;
    widths.get(index).copied().unwrap_or(ROW_NUMBER_WIDTH)
}

fn csv_header(ctx: &RenderCtx<'_>, table: &CsvTable, width: f32) -> Element {
    let tokens = ctx.tokens;
    let sort = ctx.state.features.files.sort;
    let mut number = text_line("#", tokens.size_xs, tokens.text_muted);
    number.style.width = Dim::Px(ROW_NUMBER_WIDTH);
    number.style.flex_shrink = 0.0;
    number.style.padding = Edges::xy(8.0, 0.0);
    let mut row = table_row(width)
        .with_background(tokens.bg_surface)
        .child(number);
    for (index, header) in table.headers.iter().enumerate() {
        let order = sort.filter(|(sorted, _)| *sorted == index);
        let (mark, described) = match order {
            Some((_, false)) => (" ▲", "ascending"),
            Some((_, true)) => (" ▼", "descending"),
            None => ("", "not sorted"),
        };
        let mut button = small_button(
            ctx,
            &format!("file-csv-sort-{index}"),
            format!("{header}{mark}"),
            ButtonVariant::Ghost,
            None,
            FilesAction::SortColumn(index).into(),
        )
        .with_label(header.clone())
        .with_value(described);
        button.style.width = Dim::Px(column(ctx, index));
        button.style.flex_shrink = 0.0;
        button.style.justify_content = Justify::Start;
        button.style.overflow_clip = true;
        button.style.padding = Edges::xy(8.0, 0.0);
        row = row.child(button);
    }
    row
}

fn csv_row(ctx: &RenderCtx<'_>, table: &CsvTable, at: usize, width: f32) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Sans,
        size: tokens.size_sm,
        weight: FontWeight::Regular,
        line_height: 1.45,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: false,
    };
    let cell = |value: &str, width: f32, color: Color, select: Option<Selectable>| {
        let mut text = Element::text(value, TextStyle { color, ..style });
        if let Some(select) = select {
            text = text.with_selectable(select);
        }
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(width)
                    .shrink(0.0)
                    .px(8.0)
                    .align(Align::Center)
                    .clip(),
            )
            .child(text)
    };
    let number = (at + 1).to_string();
    let mut row = table_row(width)
        .with_test_id(format!("file-csv-row-{number}"))
        .with_label(table.rows[at].join(", "))
        .child(cell(&number, ROW_NUMBER_WIDTH, tokens.text_muted, None));
    for (index, value) in table.rows[at].iter().enumerate() {
        let select = Selectable {
            key: format!("file-csv/{at}/{index}"),
            brk: if index == 0 {
                BlockBreak::Line
            } else {
                BlockBreak::Cell
            },
            ..Default::default()
        };
        let mut shown = cell(value, column(ctx, index), tokens.text_primary, Some(select));
        if value.chars().count() > 40 {
            shown = shown.with_tooltip(value.clone());
        }
        row = row.child(shown);
    }
    row
}

fn json_view(ctx: &RenderCtx<'_>, file: &FileViewerContent, json: &JsonView) -> Element {
    let tokens = ctx.tokens;
    let (summary, error) = match json {
        JsonView::Document { summary, error, .. } => (summary, error.as_deref()),
        JsonView::Lines { summary, .. } => (summary, None),
    };
    let mut controls = bar().child(
        badge(summary.clone(), Tone::Muted, tokens)
            .with_test_id("file-json-summary")
            .with_label(summary.clone()),
    );
    if let Some(error) = error {
        controls = controls
            .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 12.0))
            .child(
                text_line(error, tokens.size_xs, tokens.danger)
                    .with_test_id("file-json-error")
                    .with_tooltip(error),
            );
    }
    controls = controls.child(roger_kit::spacer());
    if matches!(json, JsonView::Document { error: None, .. }) {
        controls = controls.child(copy_button(
            ctx,
            "file-copy-formatted",
            "Copy formatted",
            "Copy formatted",
            "file-formatted",
            FileCopy::FormattedJson,
        ));
    }
    let language = Language::from_fence("json");
    let view = fill().child(controls);
    match json {
        JsonView::Document { formatted, .. } => {
            let lines: Vec<&str> = formatted.split('\n').collect();
            view.child(lines::list(
                ctx,
                lines::Code {
                    list: FILE_LINES,
                    row: "file-line",
                    label: format!("Formatted JSON of {}", file.name),
                    numbered: true,
                    language,
                    marked: None,
                },
                &lines,
            ))
        }
        JsonView::Lines {
            records,
            is_truncated,
            ..
        } => {
            let mut view = view;
            if *is_truncated {
                let notice = format!(
                    "Showing first {} records. Switch to Source or Download for the full file.",
                    records.len()
                );
                view = view.child(note(ctx, "file-json-truncated", notice));
            }
            if records.is_empty() {
                return view.child(empty_state(
                    ctx,
                    "file-json-empty",
                    "No JSON records found.",
                    "",
                    Vec::new(),
                ));
            }
            let mut list = virtual_list(
                ctx.ui,
                "file-records",
                records.len(),
                96.0,
                tokens,
                |index| record(ctx, &records[index], language),
            );
            list.style.flex_grow = 1.0;
            view.child(list.selection_region("file-records"))
        }
    }
}

fn record(
    ctx: &RenderCtx<'_>,
    record: &roger_state::logic::integrations::file_viewer::JsonlRecord,
    language: Option<Language>,
) -> Element {
    let tokens = ctx.tokens;
    let number = record.line;
    let mut head = bar().child(badge(format!("Line {number}"), Tone::Muted, tokens));
    if let Some(error) = &record.error {
        head = head.child(text_line(error, tokens.size_xs, tokens.danger));
    }
    head = head.child(roger_kit::spacer()).child(copy_button(
        ctx,
        &format!("file-record-copy-{number}"),
        "Copy",
        &format!("Copy record on line {number}"),
        &format!("file-record-{number}"),
        FileCopy::Record(number),
    ));
    let region = format!("file-record-{number}");
    let code = lines::Code {
        list: &region,
        row: &region,
        label: String::new(),
        language,
        marked: None,
        numbered: false,
    };
    let body = record.formatted.split('\n').enumerate();
    Element::column(Role::ListItem)
        .with_test_id(format!("file-record-{number}"))
        .with_label(format!("Line {number}"))
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(head)
        .children(body.map(|(index, line)| lines::line(ctx, &code, index, line)))
}
