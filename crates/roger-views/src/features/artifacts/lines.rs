use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Edges, FontKind, FontWeight, RichText, Role, Selectable, TextAlign, TextSpan,
    TextStyle,
};
use roger_kit::{code::token_color, virtual_list};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_text::highlight::{highlight_line, Language};
use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex};

const SIZE: f32 = 12.5;
const LINE_HEIGHT: f32 = 1.6;
const LINE_CACHE_MAX: usize = 8;

fn text_sig(text: &str) -> (usize, u64) {
    let bytes = text.as_bytes();
    let mut h = DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes[..bytes.len().min(64)].hash(&mut h);
    let mid = bytes.len() / 2;
    bytes[mid..bytes.len().min(mid + 64)].hash(&mut h);
    bytes[bytes.len().saturating_sub(64)..].hash(&mut h);
    (bytes.len(), h.finish())
}

type LineCacheEntry = ((usize, u64), Arc<Vec<usize>>);

static LINE_CACHE: LazyLock<Mutex<VecDeque<LineCacheEntry>>> = LazyLock::new(Mutex::default);

pub(crate) fn clear_cache() {
    if let Ok(mut cache) = LINE_CACHE.lock() {
        cache.clear();
    }
}

fn line_starts(text: &str) -> Arc<Vec<usize>> {
    let sig = text_sig(text);
    if let Ok(cache) = LINE_CACHE.lock() {
        if let Some((_, starts)) = cache.iter().find(|(k, _)| *k == sig) {
            return Arc::clone(starts);
        }
    }
    let mut starts = Vec::with_capacity((text.len() / 48).max(16));
    starts.push(0);
    for (idx, &b) in text.as_bytes().iter().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    let starts = Arc::new(starts);
    if let Ok(mut cache) = LINE_CACHE.lock() {
        if cache.len() >= LINE_CACHE_MAX {
            cache.pop_front();
        }
        cache.push_back((sig, Arc::clone(&starts)));
    }
    starts
}

pub fn line_count(text: &str) -> usize {
    line_starts(text).len()
}

fn slice_line<'a>(text: &'a str, starts: &[usize], index: usize) -> &'a str {
    let start = starts[index];
    let end = if index + 1 < starts.len() {
        starts[index + 1].saturating_sub(1)
    } else {
        text.len()
    };
    text[start..end].trim_end_matches('\r')
}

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

pub fn list_text(ctx: &RenderCtx<'_>, code: Code<'_>, text: &str) -> Element {
    let starts = line_starts(text);
    let mut list = virtual_list(
        ctx.ui,
        code.list,
        starts.len(),
        SIZE * LINE_HEIGHT,
        ctx.tokens,
        |index| line(ctx, &code, index, slice_line(text, &starts, index)),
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
