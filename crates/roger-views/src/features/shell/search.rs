use super::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, LayerKind, RichText, Role,
    SearchFilter, ShellAction, TextAlign, TextSpan, TextStyle,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{kbd_chip, label, paragraph, scroll_area, tab_pill};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use roger_state::features::shell::{search_hit_id, Search, SearchHit, ThreadPreview};

const WIDE_WINDOW: f32 = 820.0;
const LIST_HEIGHT: f32 = 360.0;
const PREVIEW_WIDTH: f32 = 248.0;

pub fn search_palette(ctx: &RenderCtx<'_>) -> Option<Element> {
    let search = ctx.state.features.shell.search.as_ref()?;
    let tokens = ctx.tokens;
    let preview = (ctx.viewport.width >= WIDE_WINDOW)
        .then(|| search.highlighted())
        .flatten();
    let width = if preview.is_some() { 740.0 } else { 560.0 };
    let width = (ctx.viewport.width - 32.0).min(width);
    let top = (ctx.viewport.height * 0.1).round();

    let header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(8.0))
        .child(
            label("Search", 15.0, FontWeight::SemiBold, tokens.text_strong)
                .with_style(LayoutStyle::default().grow(1.0)),
        )
        .child(icon_button(
            ctx,
            "search-close",
            "Close",
            IconKind::X,
            28.0,
            ShellAction::CloseSearch.into(),
        ));

    let placeholder = match search.filter {
        SearchFilter::All => "Search threads and commands…",
        SearchFilter::Threads => "Search threads…",
        SearchFilter::Commands => "Search commands…",
    };
    let input = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(12.0, 8.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_md)
        .child(
            text_field(
                ctx.ui,
                "search-input",
                FieldProps {
                    value: Some(&search.query),
                    placeholder,
                    size: 14.5,
                    on_submit: Some(ShellAction::SearchSubmit.into()),
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label(placeholder.trim_end_matches('…')),
        );

    let mut body = Element::row(Role::Region)
        .with_test_id("search-body")
        .with_style(LayoutStyle::row().gap(12.0).align(Align::Stretch))
        .child(results(ctx, search));
    if let Some(hit) = preview {
        body = body
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                    .with_background(tokens.border_subtle),
            )
            .child(preview_pane(ctx, hit, &search.query));
    }

    let card = Element::column(Role::Dialog)
        .with_test_id("search-card")
        .with_label("Search")
        .with_style(
            LayoutStyle::column()
                .w(width)
                .padding(Edges::all(14.0))
                .gap(10.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(14.0)
        .child(header)
        .child(input)
        .child(tabs(ctx, search))
        .child(body)
        .child(hints(ctx));

    let mut backdrop = Element::column(Role::Region)
        .with_test_id("search-backdrop")
        .with_style(
            LayoutStyle::column()
                .w(ctx.viewport.width)
                .h(ctx.viewport.height)
                .padding(Edges::new(top, 0.0, 0.0, 0.0))
                .align(Align::Center),
        )
        .with_background(Color::rgba(0.0, 0.0, 0.0, 0.52))
        .with_layer(LayerSpec {
            kind: LayerKind::Modal,
            anchor: None,
            placement: Placement::default(),
            dismiss: Some(ShellAction::CloseSearch.into()),
            takes_focus: true,
            autofocus: Some("search-input".to_string()),
            inert: false,
        })
        .child(card);
    backdrop.action = Some(ShellAction::CloseSearch.into());
    Some(backdrop)
}

fn tabs(ctx: &RenderCtx<'_>, search: &Search) -> Element {
    let counts = search.counts.map(|(threads, commands)| {
        [threads + commands, threads, commands].map(|count| count.to_string())
    });
    let mut row = Element::row(Role::TabList)
        .with_label("Filter results")
        .with_style(LayoutStyle::row().gap(4.0).shrink(0.0));
    for (index, filter) in SearchFilter::ALL.into_iter().enumerate() {
        let (id, name) = match filter {
            SearchFilter::All => ("search-tab-all", "All"),
            SearchFilter::Threads => ("search-tab-threads", "Threads"),
            SearchFilter::Commands => ("search-tab-commands", "Commands"),
        };
        row = row.child(tab_pill(
            id,
            name,
            counts.as_ref().map(|counts| counts[index].as_str()),
            search.filter == filter,
            ShellAction::SearchFilter(filter).into(),
            ctx.is_hovered(id),
            ctx.tokens,
        ));
    }
    row
}

fn results(ctx: &RenderCtx<'_>, search: &Search) -> Element {
    let tokens = ctx.tokens;
    let column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0));
    if search.is_empty() {
        return column.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .h(96.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(
                    label(
                        search.empty_text(),
                        13.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )
                    .with_test_id("search-empty"),
                ),
        );
    }
    let mut list = scroll_area(ctx.ui, "search-results", tokens)
        .with_label("Search results")
        .with_style(
            LayoutStyle::column()
                .min_h(0.0)
                .max_h(LIST_HEIGHT.min(ctx.viewport.height * 0.5))
                .gap(2.0)
                .clip(),
        );
    let mut index = 0;
    for group in &search.groups {
        list = list.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(6.0, 10.0, 4.0, 10.0))
                        .shrink(0.0),
                )
                .child(label(
                    group.label.to_uppercase(),
                    11.0,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                )),
        );
        for hit in &group.hits {
            list = list.child(row(ctx, search, hit, index));
            index += 1;
        }
    }
    column.child(list)
}

fn row(ctx: &RenderCtx<'_>, search: &Search, hit: &SearchHit, index: usize) -> Element {
    let tokens = ctx.tokens;
    let active = index == search.active;
    let icon = if hit.thread.is_some() {
        IconKind::Layers
    } else {
        IconKind::Bolt
    };
    let line = |text: &str, size: f32, weight, color| {
        highlighted(ctx, text, &search.query, size, weight, color, false)
    };
    let text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .clip(),
        )
        .child(line(
            &hit.title,
            13.0,
            FontWeight::Medium,
            tokens.text_strong,
        ))
        .child(line(
            &hit.subtitle,
            12.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    let mut row = Element::row(Role::MenuItem)
        .with_test_id(search_hit_id(index))
        .with_label(format!("{}, {}", hit.title, hit.subtitle))
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(10.0, 7.0))
                .gap(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if active {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_md)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer)
        .with_action(ShellAction::SearchChoose(hit.target.clone()).into())
        .child(Element::icon(icon, tokens.text_muted, 14.0))
        .child(text);
    if let Some(shortcut) = &hit.shortcut {
        row = row.child(kbd_chip(shortcut, false, tokens));
    }
    row
}

fn highlighted(
    ctx: &RenderCtx<'_>,
    text: &str,
    query: &str,
    size: f32,
    weight: FontWeight,
    color: Color,
    wrap: bool,
) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Sans,
        size,
        weight,
        line_height: 1.4,
        color,
        align: TextAlign::Left,
        wrap,
    };
    let span = |part: &str, matched: bool| {
        let mut span = TextSpan::new(part.to_string(), &style);
        if matched {
            span.color = tokens.accent_text;
            span.weight = FontWeight::SemiBold;
        }
        span
    };
    let needle = query.trim().to_lowercase();
    let haystack = text.to_lowercase();
    let mut spans = Vec::new();
    let mut from = 0;
    // why: lowercasing can change byte lengths, which would put the marks in the wrong place.
    if !needle.is_empty() && haystack.len() == text.len() {
        for (at, found) in haystack.match_indices(&needle) {
            if !text.is_char_boundary(at) || !text.is_char_boundary(at + found.len()) {
                break;
            }
            spans.push(span(&text[from..at], false));
            spans.push(span(&text[at..at + found.len()], true));
            from = at + found.len();
        }
    }
    spans.push(span(&text[from..], false));
    spans.retain(|span| !span.text.is_empty());
    Element::rich_text(RichText {
        wrap,
        ..RichText::new(&style, spans)
    })
}

fn preview_pane(ctx: &RenderCtx<'_>, hit: &SearchHit, query: &str) -> Element {
    let tokens = ctx.tokens;
    let icon = if hit.thread.is_some() {
        IconKind::Layers
    } else {
        IconKind::Bolt
    };
    let head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(8.0).align(Align::Start))
        .child(Element::icon(icon, tokens.text_muted, 15.0))
        .child(
            paragraph(hit.title.clone(), 13.5, tokens.text_strong, 1.35)
                .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        );
    let pane = scroll_area(ctx.ui, "search-preview", tokens)
        .with_label("Preview")
        .with_style(
            LayoutStyle::column()
                .w(PREVIEW_WIDTH)
                .min_h(0.0)
                .max_h(LIST_HEIGHT.min(ctx.viewport.height * 0.5))
                .shrink(0.0)
                .gap(8.0)
                .clip(),
        )
        .child(head);
    match &hit.thread {
        Some(thread) => thread_preview(ctx, pane, thread, query),
        None => {
            let mut pane = pane.child(paragraph(
                hit.subtitle.clone(),
                12.5,
                tokens.text_secondary,
                1.45,
            ));
            if let Some(shortcut) = &hit.shortcut {
                pane = pane.child(detail(ctx, "Shortcut", shortcut));
            }
            pane.child(label(
                "Press ↵ to run",
                12.0,
                FontWeight::Regular,
                tokens.text_muted,
            ))
        }
    }
}

fn thread_preview(
    ctx: &RenderCtx<'_>,
    mut pane: Element,
    thread: &ThreadPreview,
    query: &str,
) -> Element {
    let tokens = ctx.tokens;
    let project = thread
        .project
        .as_ref()
        .map_or("No project", |(name, _)| name.as_str());
    let mut project_row = detail(ctx, "Project", project);
    let color = thread
        .project
        .as_ref()
        .and_then(|(_, color)| Color::parse_css(color).ok());
    if let Some(color) = color {
        project_row = project_row.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                .with_background(color)
                .with_radius(4.0),
        );
    }
    pane = pane.child(project_row);
    for (name, value) in [
        ("Ticket", &thread.ticket),
        ("Branch", &thread.branch),
        ("Model", &thread.model),
    ] {
        if let Some(value) = value {
            pane = pane.child(detail(ctx, name, value));
        }
    }
    pane.child(detail(ctx, "Status", &thread.status))
        .child(label(
            thread.snippet_label,
            11.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(highlighted(
            ctx,
            &thread.snippet,
            query,
            12.5,
            FontWeight::Regular,
            tokens.text_secondary,
            true,
        ))
}

fn detail(ctx: &RenderCtx<'_>, name: &str, value: &str) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Region)
        .with_label(format!("{name}: {value}"))
        .with_style(LayoutStyle::row().gap(8.0).align(Align::Center).shrink(0.0))
        .child(
            label(name, 12.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().w(56.0).shrink(0.0)),
        )
        .child(label(
            value,
            12.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
}

fn hints(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Region)
        .with_test_id("search-hints")
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    let hints: [(&[&str], &str); 4] = [
        (&["↑", "↓"], "Navigate"),
        (&["↵"], "Open"),
        (&["Tab"], "Filter"),
        (&["Esc"], "Close"),
    ];
    for (keys, what) in hints {
        for key in keys {
            row = row.child(kbd_chip(key, false, tokens));
        }
        row = row.child(
            label(what, 11.5, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().margin(Edges::new(0.0, 8.0, 0.0, 0.0))),
        );
    }
    row
}
