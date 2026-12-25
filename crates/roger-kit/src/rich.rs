use crate::primitives::{badge, divider, heading, hstack, label, mono_line, paragraph, vstack, Tone};
use roger_core::{
    Border, Color, Edges, FontKind, FontWeight, IconKind, ResolvedTokens, Role, TextAlign,
    TextStyle, ThemeMode,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_text::{parse_markdown, parse_unified_diff, AlertKind, DiffLineKind, MdBlock};

pub fn markdown_view(markdown: &str, tokens: &ResolvedTokens) -> Element {
    let blocks = parse_markdown(markdown);
    let mut root = vstack(tokens.space_2).with_style(LayoutStyle::column().w_full().gap(tokens.space_2));

    for block in blocks {
        let el = match block {
            MdBlock::Heading { level, text } => heading(level, text, tokens),
            MdBlock::Paragraph(text) => {
                paragraph(text, tokens.size_base, tokens.text_primary, tokens.line_height)
            }
            MdBlock::BulletList(items) => {
                let mut list = Element::column(Role::List)
                    .with_style(LayoutStyle::column().w_full().gap(6.0));
                for item in items {
                    let dot = Element::container(Role::Region)
                        .with_style(
                            LayoutStyle::default()
                                .w(5.0)
                                .h(5.0)
                                .margin(Edges::new(7.0, 0.0, 0.0, 2.0))
                                .shrink(0.0),
                        )
                        .with_background(tokens.text_muted)
                        .with_radius(2.5);

                    let row = Element::row(Role::ListItem)
                        .with_label(item.clone())
                        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Start))
                        .child(dot)
                        .child(
                            paragraph(
                                item,
                                tokens.size_base,
                                tokens.text_primary,
                                tokens.line_height,
                            )
                            .with_style(LayoutStyle::default().grow(1.0)),
                        );
                    list = list.child(row);
                }
                list
            }
            MdBlock::CodeBlock { lang, code } => {
                let code_bg = match tokens.theme {
                    ThemeMode::Dark => tokens.bg_sidebar,
                    ThemeMode::Light => tokens.bg_composer,
                };
                let mut box_el = Element::column(Role::CodeBlock)
                    .with_label(lang.as_deref().unwrap_or("code"))
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(12.0, 8.0))
                            .gap(4.0),
                    )
                    .with_background(code_bg)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(tokens.radius_md);

                if let Some(language) = lang {
                    box_el = box_el.child(hstack(6.0).child(badge(language, Tone::Muted, tokens)));
                }
                box_el.child(mono_line(code, tokens.size_sm, tokens.text_primary))
            }
            MdBlock::Alert { kind, text } => render_alert(kind, &text, tokens),
            MdBlock::Divider => divider(tokens),
        };
        root = root.child(el);
    }

    root
}

fn render_alert(kind: AlertKind, text: &str, tokens: &ResolvedTokens) -> Element {
    let (title, tone, icon) = match kind {
        AlertKind::Note => ("Note", Tone::Accent, IconKind::Info),
        AlertKind::Tip => ("Tip", Tone::Success, IconKind::Sparkle),
        AlertKind::Important => ("Important", Tone::Merged, IconKind::Bolt),
        AlertKind::Warning => ("Warning", Tone::Warning, IconKind::AlertTriangle),
        AlertKind::Caution => ("Caution", Tone::Danger, IconKind::AlertTriangle),
    };
    let (bg, border, fg) = tone.colors(tokens);
    let accent_bar_color = tone.dot_color(tokens);

    let bar = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(3.0).shrink(0.0))
        .with_background(accent_bar_color);

    let header = hstack(6.0)
        .child(Element::icon(icon, fg, 13.0))
        .child(label(title, tokens.size_sm, FontWeight::SemiBold, fg));

    let mut content = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).padding(Edges::xy(10.0, 7.0)).gap(3.0))
        .child(header);

    if !text.is_empty() {
        content = content.child(paragraph(
            text,
            tokens.size_sm,
            tokens.text_primary,
            tokens.line_height,
        ));
    }

    let alert_label = if text.is_empty() {
        title.to_string()
    } else {
        format!("{title}: {text}")
    };

    Element::row(Role::Alert)
        .with_label(alert_label)
        .with_style(LayoutStyle::row().w_full().align(Align::Stretch).clip())
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(bar)
        .child(content)
}

fn diff_line_number(num: Option<u32>, tokens: &ResolvedTokens) -> Element {
    let text = num.map(|n| n.to_string()).unwrap_or_default();
    Element::text(
        text,
        TextStyle {
            font: FontKind::Mono,
            size: tokens.size_xs,
            weight: FontWeight::Regular,
            line_height: 1.45,
            color: tokens.text_muted,
            align: TextAlign::Right,
            wrap: false,
        },
    )
    .with_style(LayoutStyle::default().w(32.0).shrink(0.0))
}

pub fn diff_view(unified_diff: &str, tokens: &ResolvedTokens) -> Element {
    let lines = parse_unified_diff(unified_diff);
    let surface_bg = match tokens.theme {
        ThemeMode::Dark => tokens.bg_sidebar,
        ThemeMode::Light => tokens.bg_chat,
    };
    let tint_alpha = match tokens.theme {
        ThemeMode::Dark => 0.14,
        ThemeMode::Light => 0.11,
    };

    let mut container = Element::column(Role::CodeBlock)
        .with_label("diff")
        .with_style(LayoutStyle::column().w_full().clip())
        .with_background(surface_bg)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md);

    for line in lines {
        let row = match line.kind {
            DiffLineKind::FileHeader => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(10.0)
                        .py(5.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .child(Element::text(
                    line.text,
                    TextStyle {
                        font: FontKind::Mono,
                        size: tokens.size_xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.4,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                )),
            DiffLineKind::Hunk => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(10.0)
                        .py(4.0)
                        .align(Align::Center),
                )
                .with_background(tokens.accent_soft)
                .child(mono_line(line.text, tokens.size_xs, tokens.accent_text)),
            DiffLineKind::Added => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(8.0)
                        .py(2.0)
                        .gap(8.0)
                        .align(Align::Start),
                )
                .with_background(tokens.success.with_alpha(tint_alpha))
                .child(diff_line_number(line.old_line, tokens))
                .child(diff_line_number(line.new_line, tokens))
                .child(
                    mono_line(line.text, tokens.size_sm, tokens.text_primary)
                        .with_style(LayoutStyle::default().grow(1.0)),
                ),
            DiffLineKind::Removed => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(8.0)
                        .py(2.0)
                        .gap(8.0)
                        .align(Align::Start),
                )
                .with_background(tokens.danger.with_alpha(tint_alpha))
                .child(diff_line_number(line.old_line, tokens))
                .child(diff_line_number(line.new_line, tokens))
                .child(
                    mono_line(line.text, tokens.size_sm, tokens.text_primary)
                        .with_style(LayoutStyle::default().grow(1.0)),
                ),
            DiffLineKind::Context => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(8.0)
                        .py(2.0)
                        .gap(8.0)
                        .align(Align::Start),
                )
                .with_background(Color::TRANSPARENT)
                .child(diff_line_number(line.old_line, tokens))
                .child(diff_line_number(line.new_line, tokens))
                .child(
                    mono_line(line.text, tokens.size_sm, tokens.text_secondary)
                        .with_style(LayoutStyle::default().grow(1.0)),
                ),
        };
        container = container.child(row);
    }

    container
}
