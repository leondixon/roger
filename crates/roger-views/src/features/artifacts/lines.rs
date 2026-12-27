use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Edges, FontKind, FontWeight, RichText, Role, Selectable, TextAlign, TextSpan,
    TextStyle,
};
use roger_kit::{code::token_color, virtual_list};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_text::highlight::{highlight_line, Language};

const SIZE: f32 = 12.5;
const LINE_HEIGHT: f32 = 1.6;

pub struct Code<'a> {
    pub list: &'a str,
    pub row: &'a str,
    pub label: String,
    pub language: Option<Language>,
    pub numbered: bool,
    pub marked: Option<(usize, usize)>,
}

pub fn list(ctx: &RenderCtx<'_>, code: Code<'_>, lines: &[&str]) -> Element {
    let mut list = virtual_list(
        ctx.ui,
        code.list,
        lines.len(),
        SIZE * LINE_HEIGHT,
        ctx.tokens,
        |index| line(ctx, &code, index, lines[index].trim_end_matches('\r')),
    );
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::xy(0.0, 14.0);
    let region = code.list.to_string();
    list.with_label(code.label).selection_region(region)
}

pub fn line(ctx: &RenderCtx<'_>, code: &Code<'_>, index: usize, line: &str) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Mono,
        size: SIZE,
        weight: FontWeight::Regular,
        line_height: LINE_HEIGHT,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: true,
    };
    let number = TextStyle {
        size: 11.0,
        line_height: (SIZE * LINE_HEIGHT) / 11.0,
        color: tokens.text_muted,
        align: TextAlign::Right,
        wrap: false,
        ..style
    };
    let mut spans = Vec::new();
    let mut at = 0;
    for token in code
        .language
        .map_or_else(Vec::new, |language| highlight_line(line, language))
    {
        if token.range.start > at {
            spans.push(TextSpan::new(&line[at..token.range.start], &style));
        }
        let mut span = TextSpan::new(&line[token.range.clone()], &style);
        span.color = token_color(token.kind, tokens);
        spans.push(span);
        at = token.range.end;
    }
    // why: an empty rich text has no line, which would collapse a blank row.
    if at < line.len() || spans.is_empty() {
        let rest = if line.is_empty() { " " } else { &line[at..] };
        spans.push(TextSpan::new(rest, &style));
    }
    let select = Selectable {
        key: format!("{}/{index}", code.list),
        brk: if index == 0 {
            BlockBreak::Paragraph
        } else {
            BlockBreak::Line
        },
        ..Default::default()
    };
    let gutter = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(48.0)
                .padding(Edges::new(0.0, 14.0, 0.0, 0.0))
                .shrink(0.0)
                .align(Align::Start),
        )
        .child(
            Element::text((index + 1).to_string(), number)
                .with_style(LayoutStyle::default().grow(1.0)),
        );
    let mut text = Element::rich_text(RichText::new(&style, spans)).with_selectable(select);
    text.style.flex_grow = 1.0;
    text.style.min_width = Dim::Px(0.0);
    let number = index + 1;
    let marked = code
        .marked
        .is_some_and(|(first, last)| number >= first && number <= last);
    let mut row = Element::row(Role::ListItem)
        .with_test_id(format!("{}-{number}", code.row))
        .with_label(line)
        .with_selected(marked)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(0.0, 18.0, 0.0, if code.numbered { 0.0 } else { 20.0 }))
                .align(Align::Start),
        )
        .children(code.numbered.then_some(gutter))
        .child(text);
    if marked {
        row = row.with_background(tokens.warning.with_alpha(0.18));
    }
    row
}
