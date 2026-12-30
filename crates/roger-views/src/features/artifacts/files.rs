use super::{editing, json_viewer, lines, media, table_viewer};
use crate::features::widgets::{banner, loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, DocumentsAction, Edges, FileCopy, FilesAction, FontWeight, IconKind, MdEvent,
    NativeAction, Role, UiAction, WebAuth, WebContent,
};
use roger_kit::{
    badge, label, rich::MarkdownView, scroll_area, split_wrapping_row, wrapping_row, ButtonVariant,
    Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    chat_file_path, task_image_path, ChatCommand, FileViewerContent, OrchTask, ReviewCommand,
};
use roger_state::features::files::{is_markdown_path, FILE_LINES};
use roger_state::features::inspector::OpenFile;
use roger_state::logic::integrations::file_target::{is_image_path, resolve_doc_relative_path};
use roger_state::logic::integrations::file_viewer::format_file_size;
use roger_state::logic::threads::age::format_full_timestamp;
use roger_text::highlight::Language;
use roger_text::md::{ImageKeys, MdOptions};

const HIGHLIGHT_MAX_LINES: usize = 4_000;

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
        return vec![picture(ctx, &source, &open.path, None, task.is_some())];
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
    let chat_id = ctx.state.file_chat_id(open).unwrap_or_default();
    let Some(file) = &files.content else {
        let command = ChatCommand::ReadFile {
            chat_id: chat_id.to_string(),
            path: open.path.clone(),
        };
        return vec![pending(ctx, &open.path, ctx.state.load_error(command))];
    };
    let textual = open.line.is_some()
        || file.is_markdown
        || matches!(file.viewer_kind.as_str(), "code" | "text" | "json");
    let Some(content) = file.content.as_deref().filter(|_| textual) else {
        return vec![path_line(ctx, &file.display_path), rich(ctx, file)];
    };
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
            .min_w(0.0)
            .shrink(0.0)
            .padding(Edges::new(12.0, 16.0, 12.0, 20.0))
            .gap(12.0)
            .align(Align::Center),
    )
}

fn path_line(ctx: &RenderCtx<'_>, path: &str) -> Element {
    let tokens = ctx.tokens;
    bar().child(
        roger_kit::mono_line(path, tokens.size_xs, tokens.text_muted)
            .with_test_id("file-path")
            .with_tooltip(path)
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
            .ellipsis(),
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
    let files = &ctx.state.features.files;
    let mut head = path_line(ctx, path).child(roger_kit::spacer());
    if files.json.is_some() {
        head = head.child(json_mode_switch(ctx, !files.show_raw));
    } else if files.table.is_some() {
        let toggle_label = if files.show_raw { "Table" } else { "Raw" };
        head = head.child(
            small_button(
                ctx,
                "file-toggle-raw",
                toggle_label,
                ButtonVariant::Ghost,
                None,
                FilesAction::ToggleRawView.into(),
            )
            .with_label(if files.show_raw {
                "Switch to table view"
            } else {
                "Switch to raw view"
            }),
        );
    }
    head = head.child(copy_button(
        ctx,
        "file-copy",
        "Copy",
        "Copy file",
        "file-content",
        FileCopy::Content,
    ));
    let mut parts = vec![head];
    if let Some(json) = files.json.as_ref().filter(|_| !files.show_raw) {
        if truncated {
            let notice = "Preview truncated to the first section of the file.";
            parts.push(note(ctx, "file-truncated", notice.to_string()));
        }
        parts.push(json_viewer::build_file(ctx, path, json));
        return parts;
    }
    if let Some(table) = files.table.as_ref().filter(|_| !files.show_raw) {
        if truncated {
            let notice = "Preview truncated to the first section of the file.";
            parts.push(note(ctx, "file-truncated", notice.to_string()));
        }
        parts.push(table_viewer::build_table(ctx, path, table));
        return parts;
    }
    if truncated {
        let notice = "Preview truncated to the first section of the file.";
        parts.push(note(ctx, "file-truncated", notice.to_string()));
    }
    if markdown && open.line.is_none() {
        parts.push(markdown_body(ctx, task, open, path, content, image));
        return parts;
    }
    let total_lines = lines::line_count(content);
    let marked = open.line.map(|first| {
        let last = open.line_end.unwrap_or(first).max(first);
        (first as usize, last as usize)
    });
    parts.push(lines::list_text(
        ctx,
        lines::Code {
            list: FILE_LINES,
            row: "file-line",
            label: format!("Source of {path}"),
            numbered: true,
            language: Language::from_path(path).filter(|_| total_lines <= HIGHLIGHT_MAX_LINES),
            marked,
        },
        content,
    ));
    parts
}

fn markdown_body(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    open: &OpenFile,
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
                chat_id: open.chat_id.clone(),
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
        "image" | "svg" => picture(ctx, &file.raw_url, &file.name, Some(file), false),
        "html" => match &file.content {
            Some(html) => page(ctx, file, html),
            None => binary(ctx, file, NO_PREVIEW),
        },
        "pdf" => pdf(ctx, file),
        "video" | "audio" => media(ctx, file),
        "csv" => match &files.table {
            Some(table) => table_viewer::build_table(ctx, &file.name, table),
            None => binary(ctx, file, NO_PREVIEW),
        },
        "json" => match &files.json {
            Some(json) => json_viewer::build_file(ctx, &file.name, json),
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
    has_followup: bool,
) -> Element {
    let rail_w = if has_followup && ctx.state.features.artifacts.rail {
        284.0
    } else {
        0.0
    };
    let chrome_h = if has_followup { 210.0 } else { 170.0 };
    media::picture(
        ctx,
        &media::PictureSpec {
            prefix: "file",
            source,
            name,
            mime: file.map_or("image/png", |file| file.mime.as_str()),
            attachment_id: source,
            image_label: format!("Image preview of {name}"),
            copy_url: file
                .is_some_and(|file| file.viewer_kind == "image")
                .then_some(source),
            rounded: false,
            avail_w: (ctx.viewport.width - rail_w - 32.0).max(1.0),
            avail_h: (ctx.viewport.height - chrome_h).max(1.0),
        },
    )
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
    let mut notice = split_wrapping_row(6.0)
        .child(
            text_line(
                "Interactive HTML preview · isolated sandbox",
                tokens.size_xs,
                tokens.text_muted,
            )
            .ellipsis(),
        )
        .child(
            wrapping_row(6.0)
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
                .child(
                    open_externally(ctx, file, "External").with_tooltip("Open in system browser"),
                ),
        );
    notice.style = notice
        .style
        .shrink(0.0)
        .padding(Edges::new(12.0, 16.0, 12.0, 20.0));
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
    let actions = wrapping_row(8.0)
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
        .with_style(
            LayoutStyle::column()
                .w(460.0)
                .max_w_full()
                .min_w(0.0)
                .shrink(0.0)
                .gap(10.0),
        )
        .child(
            label(
                file.name.clone(),
                tokens.size_base,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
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

fn json_mode_switch(ctx: &RenderCtx<'_>, formatted: bool) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::TabList)
        .with_label("View mode")
        .with_style(
            LayoutStyle::row()
                .gap(2.0)
                .padding(Edges::all(2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .arrow_navigation(true)
        .child(editing::seg_button(
            ctx,
            "file-mode-formatted",
            "Formatted",
            IconKind::Eye,
            formatted,
            FilesAction::SetRawView(false).into(),
        ))
        .child(editing::seg_button(
            ctx,
            "file-mode-source",
            "Source",
            IconKind::Code,
            !formatted,
            FilesAction::SetRawView(true).into(),
        ))
}
