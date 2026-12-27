use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, Edges, FontKind, FontWeight, IconKind, LayerKind, RichText, Role,
    SearchFilter, Shadow, ShellAction, SpanChip, TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{divider, focus_ringed, label, paragraph, scroll_area};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use roger_state::features::shell::{search_hit_id, Search, SearchHit, ThreadPreview};

const WIDE_WINDOW: f32 = 820.0;
const LIST_HEIGHT: f32 = 360.0;
const PREVIEW_WIDTH: f32 = 248.0;

fn close_button(ctx: &RenderCtx<'_>, test_id: &str, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let bg = if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label("Close")
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(IconKind::X, fg, 15.0));
    focus_ringed(btn, ctx.is_focused(test_id), tokens)
}

fn search_kbd(text: &str, muted: bool, ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let color = if muted {
        tokens.text_muted
    } else {
        tokens.text_secondary
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .min_w(16.0)
                .h(16.0)
                .px(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_active)
        .with_radius(4.0)
        .child(label(text, 10.5, FontWeight::Regular, color))
}

pub fn search_palette(ctx: &RenderCtx<'_>) -> Option<Element> {
    let search = ctx.state.features.shell.search.as_ref()?;
    let tokens = ctx.tokens;
    let preview = (ctx.viewport.width >= WIDE_WINDOW)
        .then(|| search.highlighted())
        .flatten();
    let width = if preview.is_some() { 740.0 } else { 560.0 };
    let width = (ctx.viewport.width - 32.0).min(width);
    let top = (ctx.viewport.height * 0.18).round();

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(18.0, 18.0, 12.0, 18.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(
            label("Search", 15.0, FontWeight::SemiBold, tokens.text_strong)
                .with_role(Role::Heading)
                .with_style(LayoutStyle::default().grow(1.0)),
        )
        .child(close_button(
            ctx,
            "search-close",
            ShellAction::CloseSearch.into(),
        ));

    let placeholder = match search.filter {
        SearchFilter::All => "Search threads and commands…",
        SearchFilter::Threads => "Search threads…",
        SearchFilter::Commands => "Search commands…",
    };
    let input_bg = if ctx.is_focused("search-input") {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let input = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .margin(Edges::new(0.0, 0.0, 8.0, 0.0))
                .gap(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(input_bg)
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

    let mut body_style = LayoutStyle::row().w_full().align(Align::Stretch);
    if preview.is_some() {
        body_style = body_style.gap(12.0).min_h(196.0);
    }
    let mut body = Element::row(Role::Region)
        .with_test_id("search-body")
        .with_style(body_style)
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

    let content = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().p(18.0).shrink(0.0))
        .child(input)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .margin(Edges::new(0.0, 0.0, 10.0, 0.0))
                        .shrink(0.0),
                )
                .child(tabs(ctx, search)),
        )
        .child(body);

    let card = Element::column(Role::Dialog)
        .with_test_id("search-card")
        .with_label("Search")
        .with_style(LayoutStyle::column().w(width).shrink(0.0).clip())
        .with_background(tokens.bg_elevated)
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tokens.shadow_modal,
        })
        .child(header)
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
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
        .with_background(Color::rgba(0.0, 0.0, 0.0, 0.50))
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
    let tokens = ctx.tokens;
    let is_light = tokens.bg_elevated.r > 0.5;
    let counts = search.counts.map(|(threads, commands)| {
        [threads + commands, threads, commands].map(|count| count.to_string())
    });
    let mut track = Element::row(Role::TabList)
        .with_label("Filter results")
        .with_style(
            LayoutStyle::row()
                .p(2.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_radius(9.0);
    for (index, filter) in SearchFilter::ALL.into_iter().enumerate() {
        let (id, name) = match filter {
            SearchFilter::All => ("search-tab-all", "All"),
            SearchFilter::Threads => ("search-tab-threads", "Threads"),
            SearchFilter::Commands => ("search-tab-commands", "Commands"),
        };
        let active = search.filter == filter;
        let hovered = ctx.is_hovered(id);
        let bg = if active {
            if is_light {
                Color::WHITE
            } else {
                tokens.bg_surface_active
            }
        } else {
            Color::TRANSPARENT
        };
        let fg = if active {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let mut pill = Element::row(Role::Tab)
            .with_test_id(id)
            .with_label(name)
            .with_selected(active)
            .with_action(ShellAction::SearchFilter(filter).into())
            .with_cursor(CursorKind::Pointer)
            .with_background(bg)
            .with_radius(7.0)
            .with_style(
                LayoutStyle::row()
                    .h(26.0)
                    .px(10.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(label(name, 12.0, FontWeight::Medium, fg));
        if active && is_light {
            pill = pill.with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.08),
            });
        }
        if let Some(count) = counts.as_ref().map(|c| c[index].as_str()) {
            let (badge_bg, badge_fg) = if active {
                (tokens.accent_soft, tokens.accent_text)
            } else {
                (tokens.bg_surface_hover, tokens.text_secondary)
            };
            pill = pill.child(
                Element::row(Role::Badge)
                    .with_style(
                        LayoutStyle::row()
                            .h(16.0)
                            .px(5.0)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_background(badge_bg)
                    .with_radius(999.0)
                    .child(label(count, 10.5, FontWeight::Medium, badge_fg)),
            );
        }
        track = track.child(pill);
    }
    track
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
                        .padding(Edges::xy(12.0, 24.0))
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
                .clip(),
        );
    let mut index = 0;
    for (group_idx, group) in search.groups.iter().enumerate() {
        let top_pad = if group_idx == 0 { 6.0 } else { 12.0 };
        list = list.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(top_pad, 10.0, 4.0, 10.0))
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
                .padding(Edges::xy(10.0, 8.0))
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
        row = row.child(search_kbd(shortcut, true, ctx));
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
            span.chip = Some(SpanChip {
                fill: tokens.accent_soft,
                border: None,
                radius: 2.0,
                pad_x: 1.0,
            });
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
        .with_style(LayoutStyle::row().gap(8.0).align(Align::Start).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(Element::icon(icon, tokens.text_muted, 15.0)),
        )
        .child(
            Element::text(
                hit.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.5,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        );
    let pane = scroll_area(ctx.ui, "search-preview", tokens)
        .with_label("Preview")
        .with_style(
            LayoutStyle::column()
                .w(PREVIEW_WIDTH)
                .min_h(0.0)
                .max_h(LIST_HEIGHT.min(ctx.viewport.height * 0.5))
                .padding(Edges::new(2.0, 2.0, 2.0, 14.0))
                .shrink(0.0)
                .clip(),
        )
        .child(head);
    match &hit.thread {
        Some(thread) => thread_preview(ctx, pane, thread, query),
        None => {
            let mut pane = pane.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .margin(Edges::new(8.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(paragraph(
                        hit.subtitle.clone(),
                        12.5,
                        tokens.text_secondary,
                        1.45,
                    )),
            );
            if let Some(shortcut) = &hit.shortcut {
                pane = pane.child(
                    Element::row(Role::Region)
                        .with_label(format!("Shortcut: {shortcut}"))
                        .with_style(
                            LayoutStyle::row()
                                .margin(Edges::new(10.0, 0.0, 0.0, 0.0))
                                .gap(8.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .child(label(
                            "Shortcut",
                            12.5,
                            FontWeight::Regular,
                            tokens.text_muted,
                        ))
                        .child(search_kbd(shortcut, false, ctx)),
                );
            }
            pane.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .margin(Edges::new(12.0, 0.0, 0.0, 0.0))
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .child(label(
                        "Press",
                        11.5,
                        FontWeight::Regular,
                        tokens.text_muted,
                    ))
                    .child(search_kbd("↵", false, ctx))
                    .child(label(
                        "to run",
                        11.5,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            )
        }
    }
}

fn thread_preview(
    ctx: &RenderCtx<'_>,
    pane: Element,
    thread: &ThreadPreview,
    query: &str,
) -> Element {
    let tokens = ctx.tokens;
    let project = thread
        .project
        .as_ref()
        .map_or("No project", |(name, _)| name.as_str());
    let color = thread
        .project
        .as_ref()
        .and_then(|(_, color)| Color::parse_css(color).ok());
    let mut project_val = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(5.0)
                .align(Align::Center)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .clip(),
        );
    if let Some(color) = color {
        project_val = project_val.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(color)
                .with_radius(3.5),
        );
    }
    project_val = project_val.child(label(
        project,
        12.5,
        FontWeight::Regular,
        tokens.text_secondary,
    ));

    let mut meta = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .margin(Edges::new(10.0, 0.0, 0.0, 0.0))
                .gap(5.0)
                .shrink(0.0),
        )
        .child(meta_row(
            ctx,
            IconKind::Folder,
            &format!("Project: {project}"),
            project_val,
        ));

    if let Some(ticket) = &thread.ticket {
        meta = meta.child(meta_text(ctx, IconKind::Layers, "Ticket", ticket));
    }
    if let Some(branch) = &thread.branch {
        meta = meta.child(meta_text(ctx, IconKind::GitBranch, "Branch", branch));
    }
    if let Some(model) = &thread.model {
        meta = meta.child(meta_text(ctx, IconKind::Cpu, "Model", model));
    }
    meta = meta.child(meta_text(ctx, IconKind::Clock, "Status", &thread.status));

    let snippet = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .margin(Edges::new(12.0, 0.0, 0.0, 0.0))
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .w_full()
                        .h(1.0)
                        .margin(Edges::new(0.0, 0.0, 6.0, 0.0))
                        .shrink(0.0),
                )
                .with_background(tokens.border_subtle),
        )
        .child(label(
            thread.snippet_label.to_uppercase(),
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
            tokens.text_primary,
            true,
        ));

    pane.child(meta).child(snippet)
}

fn meta_row(ctx: &RenderCtx<'_>, icon: IconKind, aria: &str, value: Element) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Region)
        .with_label(aria)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(14.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(icon, tokens.text_muted, 12.0)),
        )
        .child(value)
}

fn meta_text(ctx: &RenderCtx<'_>, icon: IconKind, name: &str, value: &str) -> Element {
    let tokens = ctx.tokens;
    meta_row(
        ctx,
        icon,
        &format!("{name}: {value}"),
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .clip(),
            )
            .child(label(
                value,
                12.5,
                FontWeight::Regular,
                tokens.text_secondary,
            )),
    )
}

fn hints(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Region)
        .with_test_id("search-hints")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(18.0, 12.0))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Start)
                .shrink(0.0),
        );
    let hints: [(&[&str], &str); 4] = [
        (&["↑", "↓"], "Navigate"),
        (&["↵"], "Open"),
        (&["Tab"], "Filter"),
        (&["Esc"], "Close"),
    ];
    for (idx, (keys, what)) in hints.into_iter().enumerate() {
        if idx > 0 {
            let sep_color = Color::rgba(
                tokens.text_muted.r,
                tokens.text_muted.g,
                tokens.text_muted.b,
                tokens.text_muted.a * 0.6,
            );
            row = row.child(label("·", 11.5, FontWeight::Regular, sep_color));
        }
        let mut group = Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(3.0).align(Align::Center).shrink(0.0));
        for key in keys {
            group = group.child(search_kbd(key, false, ctx));
        }
        group = group.child(label(what, 11.5, FontWeight::Regular, tokens.text_muted));
        row = row.child(group);
    }
    row
}
