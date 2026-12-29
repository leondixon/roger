//! why: controls whose event has no action are left out, so a read-only view shows no dead buttons.

use std::ops::Range;
use crate::code::{code_lines, code_panel, scroll_x, text_button, CodeBlock, CopyPrefix};
use crate::primitives::{hstack, label, spacer};
use crate::table::table;
use crate::{menu, Interaction, MenuItem};
use roger_protocol::{delivery_for, validate_block, BlockDelivery, TerminalTarget};
use roger_core::{
    AnchorTo, BlockBreak, Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, ObjectFit,
    PillLead, ResolvedTokens, RichText, Role, Selectable, Size, SpanChip, SpanPill, TextAlign,
    TextSpan, TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_layout::{ElementKind, Align, Element, Justify, LayoutStyle, Placement};
use roger_text::highlight::Language;
use roger_text::md::{self, is_tight, Block, CellAlign, Inline, IssueLinks, LinkTarget, ListItem, MdOptions, Slide};
use roger_text::AlertKind;
use std::cell::{Cell, RefCell};

pub use roger_core::{MdEvent, MdViewState};

pub type EventAction<'a> = &'a dyn Fn(MdEvent) -> Option<UiAction>;
pub type ImageSize<'a> = &'a dyn Fn(&str) -> Option<Size>;
pub type DiagramHost<'a> = &'a dyn Fn(&str) -> Option<Element>;

pub struct StatusMark {
    pub text: String,
    pub status: Option<String>,
    pub tone: Color,
    pub icon: Option<IconKind>,
    pub gone: bool,
    pub hovered: bool,
}

pub fn apply_status_mark(span: &mut TextSpan, mark: StatusMark, tokens: &ResolvedTokens) {
    span.text = mark.text;
    span.size = 12.5;
    span.weight = FontWeight::Medium;
    span.color = if mark.gone {
        tokens.text_secondary
    } else {
        tokens.text_primary
    };
    let border_color = if !mark.gone && mark.hovered {
        tokens.text_muted
    } else {
        tokens.border_medium
    };
    let border = if mark.gone {
        Border::dashed(1.0, border_color)
    } else {
        Border::new(1.0, border_color)
    };
    span.chip = Some(SpanChip {
        fill: Color::TRANSPARENT,
        border: Some(border),
        radius: 6.0,
        pad_x: 7.0,
    });
    span.pill = Some(SpanPill {
        lead: Some(match mark.icon {
            Some(kind) => PillLead::Icon {
                kind,
                color: mark.tone,
                size: 13.0,
            },
            None => PillLead::Dot {
                color: mark.tone,
                size: 6.0,
            },
        }),
        suffix: mark.status.unwrap_or_default(),
        suffix_color: mark.tone,
        suffix_size: 11.5,
        height: 21.0,
    });
}

pub type StatusMarks<'a> = &'a dyn Fn(&str, &str) -> Option<StatusMark>;

type ErasedStatusMarks = *const (dyn Fn(&str, &str) -> Option<StatusMark> + 'static);

thread_local! {
    static DEFAULT_ISSUES: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
    static DEFAULT_STATUSES: Cell<Option<ErasedStatusMarks>> = const { Cell::new(None) };
}

pub fn with_markdown_defaults<R>(
    issues: Option<(&str, &[String])>,
    statuses: Option<StatusMarks<'_>>,
    f: impl FnOnce() -> R,
) -> R {
    struct Guard {
        prev_issues: Option<(String, Vec<String>)>,
        prev_statuses: Option<ErasedStatusMarks>,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            DEFAULT_ISSUES.with(|slot| *slot.borrow_mut() = self.prev_issues.take());
            DEFAULT_STATUSES.with(|slot| slot.set(self.prev_statuses));
        }
    }
    let owned_issues = issues.map(|(url_key, team_keys)| (url_key.to_string(), team_keys.to_vec()));
    let prev_issues = DEFAULT_ISSUES.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), owned_issues));
    let erased = statuses.map(|s| {
        let raw: *const dyn Fn(&str, &str) -> Option<StatusMark> = s;
        // SAFETY: `Guard` restores `prev_statuses` before `statuses` goes out of scope.
        unsafe { std::mem::transmute::<*const dyn Fn(&str, &str) -> Option<StatusMark>, ErasedStatusMarks>(raw) }
    });
    let prev_statuses = DEFAULT_STATUSES.with(|slot| slot.replace(erased));
    let _guard = Guard {
        prev_issues,
        prev_statuses,
    };
    f()
}

fn with_default_issues<R>(f: impl FnOnce(Option<IssueLinks<'_>>) -> R) -> R {
    DEFAULT_ISSUES.with(|slot| {
        let borrow = slot.borrow();
        let links = borrow.as_ref().map(|(url_key, team_keys)| IssueLinks {
            url_key: url_key.as_str(),
            team_keys: team_keys.as_slice(),
        });
        f(links)
    })
}

fn lookup_default_status(reference: &str, written: &str) -> Option<StatusMark> {
    DEFAULT_STATUSES.with(|slot| {
        let raw = slot.get()?;
        // SAFETY: `with_markdown_defaults` keeps the target alive for the duration of the scope.
        unsafe { (&*raw)(reference, written) }
    })
}

const REFERENCE_HOVER: &str = "inline-ref:";

pub fn reference_hover(reference: &str) -> String {
    format!("{REFERENCE_HOVER}{reference}")
}

pub fn hovered_reference(test_id: &str) -> Option<&str> {
    let (reference, _) = test_id.strip_prefix(REFERENCE_HOVER)?.rsplit_once('#')?;
    Some(reference)
}

pub struct HighlightMark<'a> {
    pub quote: &'a str,
    pub fill: Color,
    pub border: Option<Border>,
    pub hover_id: Option<String>,
    pub action: Option<UiAction>,
}

pub fn highlight_marks(root: &mut Element, marks: &[HighlightMark<'_>]) {
    if marks.is_empty() {
        return;
    }
    let mut shown = String::new();
    each_selectable(root, &mut |text| {
        for span in &text.spans {
            shown.extend(span.text.chars().filter(|c| !c.is_whitespace()));
        }
    });
    let ranges: Vec<(Range<usize>, usize)> = marks
        .iter()
        .enumerate()
        .filter_map(|(idx, mark)| {
            let quote: String = mark.quote.split_whitespace().collect();
            let start = shown.find(&quote).filter(|_| !quote.is_empty())?;
            Some((start..start + quote.len(), idx))
        })
        .collect();
    if ranges.is_empty() {
        return;
    }
    let mut at = 0;
    each_selectable(root, &mut |text| {
        let marked = std::mem::take(&mut text.spans)
            .into_iter()
            .flat_map(|span| mark_span_styled(span, &mut at, &ranges, marks))
            .collect();
        text.spans = marked;
    });
}

pub fn highlight_text(root: &mut Element, quotes: &[&str], fill: Color) {
    let marks: Vec<HighlightMark<'_>> = quotes
        .iter()
        .map(|quote| HighlightMark {
            quote,
            fill,
            border: None,
            hover_id: None,
            action: None,
        })
        .collect();
    highlight_marks(root, &marks);
}

fn each_selectable(element: &mut Element, visit: &mut impl FnMut(&mut RichText)) {
    if let ElementKind::RichText {
        text,
        select: Some(_),
    } = &mut element.kind
    {
        visit(std::sync::Arc::make_mut(text));
    }
    for child in &mut element.children {
        each_selectable(child, visit);
    }
}

fn mark_span_styled(
    span: TextSpan,
    at: &mut usize,
    ranges: &[(Range<usize>, usize)],
    marks: &[HighlightMark<'_>],
) -> Vec<TextSpan> {
    let mut runs: Vec<(Option<usize>, String)> = Vec::new();
    for c in span.text.chars() {
        let hit = if c.is_whitespace() {
            ranges
                .iter()
                .find(|(r, _)| r.start < *at && *at < r.end)
                .map(|(_, idx)| *idx)
        } else {
            let hit = ranges
                .iter()
                .find(|(r, _)| r.contains(at))
                .map(|(_, idx)| *idx);
            *at += c.len_utf8();
            hit
        };
        match runs.last_mut() {
            Some((last, run)) if *last == hit => run.push(c),
            _ => runs.push((hit, c.to_string())),
        }
    }
    let Some(first_hit) = runs.iter().find_map(|(hit, _)| *hit) else {
        return vec![span];
    };
    // why: a chip is one box, so it is tinted whole instead of being cut in two.
    if let Some(chip) = &span.chip {
        let mark = &marks[first_hit];
        let chip = SpanChip {
            fill: mark.fill,
            border: mark.border.or(chip.border),
            ..*chip
        };
        return vec![TextSpan {
            chip: Some(chip),
            action: mark.action.clone().or(span.action),
            hover: mark.hover_id.clone().or(span.hover),
            ..span
        }];
    }
    runs.into_iter()
        .map(|(hit, text)| match hit {
            Some(idx) => {
                let mark = &marks[idx];
                TextSpan {
                    text,
                    underline: true,
                    chip: Some(SpanChip {
                        fill: mark.fill,
                        border: mark.border,
                        radius: 2.0,
                        pad_x: 1.0,
                    }),
                    action: mark.action.clone().or_else(|| span.action.clone()),
                    hover: mark.hover_id.clone().or_else(|| span.hover.clone()),
                    ..span.clone()
                }
            }
            None => TextSpan {
                text,
                ..span.clone()
            },
        })
        .collect()
}

pub struct MarkdownView<'a> {
    /// why: block keys derive from it, so it must be unique within the window.
    pub key: &'a str,
    pub options: MdOptions<'a>,
    pub size: f32,
    pub line_height: f32,
    pub gap: f32,
    pub events: Option<EventAction<'a>>,
    pub image_size: Option<ImageSize<'a>>,
    pub mermaid: Option<DiagramHost<'a>>,
    pub state: Option<&'a MdViewState>,
    pub statuses: Option<StatusMarks<'a>>,
    pub run: Option<RunOptions<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunWorker {
    pub node_id: String,
    pub name: String,
    pub supported: bool,
}

#[derive(Clone, Copy)]
pub struct RunOptions<'a> {
    pub ui: &'a Interaction,
    pub worker: Option<&'a RunWorker>,
}

impl<'a> MarkdownView<'a> {
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            options: MdOptions::default(),
            size: 14.0,
            line_height: 1.62,
            gap: 10.0,
            events: None,
            image_size: None,
            mermaid: None,
            state: None,
            statuses: None,
            run: None,
        }
    }

    pub fn parse_blocks(&self, text: &str) -> std::sync::Arc<Vec<Block>> {
        if self.options.issues.is_some() {
            return md::parse_cached(text, &self.options);
        }
        with_default_issues(|issues| {
            let options = MdOptions {
                issues,
                ..self.options
            };
            md::parse_cached(text, &options)
        })
    }

    pub fn render_block(
        &self,
        blocks: &[Block],
        index: usize,
        tokens: &ResolvedTokens,
    ) -> (Element, f32) {
        let builder = Builder {
            view: self,
            tokens,
            copy: RefCell::default(),
        };
        let base = TextStyle {
            font: FontKind::Sans,
            size: self.size,
            weight: FontWeight::Regular,
            line_height: self.line_height,
            color: tokens.text_primary,
            align: TextAlign::Left,
            wrap: true,
        };
        let block = &blocks[index];
        let el = builder.block(block, &format!("{}/{index}", self.key), &base);
        let top = if index == 0 {
            0.0
        } else {
            block_margins(&blocks[index - 1], self.gap)
                .1
                .max(block_margins(block, self.gap).0)
        };
        (el, top)
    }

    pub fn inline_spans(
        &self,
        text: &str,
        base: &TextStyle,
        tokens: &ResolvedTokens,
    ) -> Vec<TextSpan> {
        let blocks = self.parse_blocks(text);
        let mut inlines = Vec::new();
        collect_block_inlines(&blocks, &mut inlines);
        let builder = Builder {
            view: self,
            tokens,
            copy: RefCell::default(),
        };
        let mut pieces = Vec::new();
        builder.inline(&inlines, &TextSpan::new("", base), None, &mut pieces);
        let mut spans = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Text(part) => spans.extend(part),
                Piece::Image { alt, .. } if !alt.is_empty() => {
                    spans.push(TextSpan::new(alt, base));
                }
                Piece::Image { .. } => {}
            }
        }
        spans
    }

    pub fn view(&self, text: &str, tokens: &ResolvedTokens) -> Element {
        if self.options.issues.is_some() {
            return self.build(md::parse_cached(text, &self.options).iter(), tokens);
        }
        with_default_issues(|issues| {
            let options = MdOptions {
                issues,
                ..self.options
            };
            self.build(md::parse_cached(text, &options).iter(), tokens)
        })
    }

    /// why: for text that is still arriving, only its last block is parsed again.
    pub fn streaming(&self, text: &str, tokens: &ResolvedTokens) -> Element {
        if self.options.issues.is_some() {
            let parts = md::parse_streaming(text, &self.options);
            let blocks: Vec<&Block> = parts.iter().flat_map(|p| p.iter()).collect();
            return self.build(blocks, tokens);
        }
        with_default_issues(|issues| {
            let options = MdOptions {
                issues,
                ..self.options
            };
            let parts = md::parse_streaming(text, &options);
            let blocks: Vec<&Block> = parts.iter().flat_map(|p| p.iter()).collect();
            self.build(blocks, tokens)
        })
    }

    fn build<'b>(
        &self,
        blocks: impl IntoIterator<Item = &'b Block>,
        tokens: &ResolvedTokens,
    ) -> Element {
        let builder = Builder {
            view: self,
            tokens,
            copy: RefCell::default(),
        };
        let base = TextStyle {
            font: FontKind::Sans,
            size: self.size,
            weight: FontWeight::Regular,
            line_height: self.line_height,
            color: tokens.text_primary,
            align: TextAlign::Left,
            wrap: true,
        };
        builder.stack(blocks, self.key, &base, self.gap)
    }
}

pub fn markdown_view(markdown: &str, tokens: &ResolvedTokens) -> Element {
    MarkdownView {
        size: tokens.size_base,
        line_height: tokens.line_height,
        gap: tokens.space_2,
        ..MarkdownView::new("md")
    }
    .view(markdown, tokens)
}

#[derive(Default, Clone)]
struct CopyState {
    prefix: CopyPrefix,
    brk: BlockBreak,
}

struct Builder<'v, 'a> {
    view: &'v MarkdownView<'a>,
    tokens: &'v ResolvedTokens,
    copy: RefCell<CopyState>,
}

enum Piece {
    Text(Vec<TextSpan>),
    Image {
        src: String,
        alt: String,
        action: Option<UiAction>,
    },
}

fn plain_text(nodes: &[Inline]) -> String {
    nodes
        .iter()
        .map(|n| match n {
            Inline::Text(t) | Inline::Code(t) | Inline::Mention { text: t, .. } => t.clone(),
            Inline::Break => " ".into(),
            Inline::Strong(c) | Inline::Emphasis(c) | Inline::Strike(c) => plain_text(c),
            Inline::Link { content, .. } => plain_text(content),
            Inline::Image { alt, .. } => alt.clone(),
        })
        .collect()
}

fn blocks_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph(c) | Block::Heading { content: c, .. } => Some(plain_text(c)),
            _ => None,
        })
        .unwrap_or_default()
}

impl Builder<'_, '_> {
    fn action(&self, event: MdEvent) -> Option<UiAction> {
        self.view.events.and_then(|f| f(event))
    }

    fn themed(&self, dark: Color, light: Color) -> Color {
        match self.tokens.theme {
            ThemeMode::Dark => dark,
            ThemeMode::Light => light,
        }
    }

    fn overlay(&self, dark: f32, light: f32) -> Color {
        self.themed(Color::rgba(1.0, 1.0, 1.0, dark), Color::rgba(0.0, 0.0, 0.0, light))
    }

    fn with_prefix<T>(&self, first: &str, rest: &str, brk: BlockBreak, f: impl FnOnce() -> T) -> T {
        let outer = self.copy.borrow().clone();
        *self.copy.borrow_mut() = CopyState {
            prefix: CopyPrefix {
                blank: outer.prefix.blank,
                first: format!("{}{first}", outer.prefix.first),
                rest: format!("{}{rest}", outer.prefix.rest),
            },
            brk,
        };
        let out = f();
        *self.copy.borrow_mut() = CopyState {
            prefix: CopyPrefix {
                blank: outer.prefix.rest.clone(),
                first: outer.prefix.rest.clone(),
                rest: outer.prefix.rest,
            },
            brk: BlockBreak::Paragraph,
        };
        out
    }

    fn take_copy(&self) -> CopyState {
        let mut copy = self.copy.borrow_mut();
        let rest = copy.prefix.rest.clone();
        std::mem::replace(
            &mut *copy,
            CopyState {
                prefix: CopyPrefix {
                    blank: rest.clone(),
                    first: rest.clone(),
                    rest,
                },
                brk: BlockBreak::Paragraph,
            },
        )
    }

    fn stack<'b>(
        &self,
        blocks: impl IntoIterator<Item = &'b Block>,
        key: &str,
        base: &TextStyle,
        gap: f32,
    ) -> Element {
        let mut column = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().min_w(0.0));
        let mut prev: Option<&Block> = None;
        for (i, block) in blocks.into_iter().enumerate() {
            let mut el = self.block(block, &format!("{key}/{i}"), base);
            let top = match prev {
                None => 0.0,
                Some(prev) => block_margins(prev, gap).1.max(block_margins(block, gap).0),
            };
            el.style.margin.top += top;
            column = column.child(el);
            prev = Some(block);
        }
        column
    }

    fn container(&self, body: &[Block], key: &str, base: &TextStyle) -> Element {
        let gap = if is_tight(body) { 4.0 } else { self.view.gap };
        self.stack(body, key, base, gap)
    }

    fn block(&self, block: &Block, key: &str, base: &TextStyle) -> Element {
        let tokens = self.tokens;
        match block {
            Block::Paragraph(content) => self.paragraph(content, key, base, self.take_copy()),
            Block::Heading { level, content, id } => {
                let scale = [1.28, 1.15, 1.05, 0.98, 0.98, 0.98][usize::from(*level - 1).min(5)];
                let style = TextStyle {
                    size: base.size * scale,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    ..base.clone()
                };
                let marks = "#".repeat(usize::from(*level));
                let mut copy = self.take_copy();
                copy.prefix.first.push_str(&format!("{marks} "));
                let heading = self
                    .paragraph(content, key, &style, copy)
                    .with_role(Role::Heading)
                    .with_label(plain_text(content));
                match id {
                    Some(id) => heading.with_test_id(format!("{}#{id}", self.view.key)),
                    None => heading,
                }
            }
            Block::Rule => Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                .with_background(tokens.border_medium),
            Block::Code { lang, code } => self.code(lang, code, key, base),
            Block::Mermaid { source, closed } => self.mermaid(source, *closed, key),
            Block::Carousel(slides) => self.carousel(slides, key, base),
            Block::Table { align, head, rows } => self.table(align, head, rows, key, base),
            Block::Quote(body) => {
                let style = TextStyle {
                    color: tokens.text_secondary,
                    ..base.clone()
                };
                let bar = Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(3.0).shrink(0.0))
                    .with_background(tokens.border_strong);
                let body = self.with_prefix("> ", "> ", BlockBreak::Paragraph, || {
                    self.container(body, key, &style)
                });
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().clip())
                    .with_background(self.overlay(0.03, 0.03))
                    .with_radii(roger_core::CornerRadii {
                        tl: 0.0,
                        bl: 0.0,
                        tr: 6.0,
                        br: 6.0,
                    })
                    .child(bar)
                    .child(
                        Element::column(Role::Region)
                            .with_style(
                                LayoutStyle::column()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .padding(Edges::xy(12.0, 6.0)),
                            )
                            .child(body),
                    )
            }
            Block::Alert { kind, body } => self.alert(*kind, body, key, base),
            Block::List {
                ordered,
                start,
                items,
            } => {
                let item_gap = if self.view.gap <= 5.0 { 2.0 } else { 4.0 };
                let mut list = Element::column(Role::List)
                    .with_style(LayoutStyle::column().w_full().gap(item_gap));
                for (i, item) in items.iter().enumerate() {
                    let number = ordered.then(|| *start as usize + i);
                    let nested = !self.copy.borrow().prefix.rest.is_empty();
                    let brk = if (i > 0 || nested) && is_tight(&item.body) {
                        BlockBreak::Line
                    } else {
                        BlockBreak::Paragraph
                    };
                    let el = self.list_item(item, number, brk, &format!("{key}/{i}"), base);
                    list = list.child(el);
                }
                list
            }
        }
    }

    fn list_item(
        &self,
        item: &ListItem,
        number: Option<usize>,
        brk: BlockBreak,
        key: &str,
        base: &TextStyle,
    ) -> Element {
        let tokens = self.tokens;
        let line = base.size * base.line_height;
        let marker = number.map_or_else(|| "- ".to_string(), |n| format!("{n}. "));
        let task = match item.task {
            Some(true) => "[x] ",
            Some(false) => "[ ] ",
            None => "",
        };
        let indent = " ".repeat(marker.len());
        let body = self.with_prefix(&format!("{marker}{task}"), &indent, brk, || {
            self.container(&item.body, key, base)
        });
        let sign = match (item.task, number) {
            (Some(checked), _) => {
                let mut mark = Element::row(Role::Region)
                    .with_label(if checked { "Done" } else { "To do" })
                    .with_style(
                        LayoutStyle::row()
                            .w(14.0)
                            .h(14.0)
                            .margin(Edges::new(((line - 14.0) * 0.5).max(0.0), 0.0, 0.0, 2.0))
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_radius(4.0);
                if checked {
                    mark = mark
                        .with_background(tokens.accent_color)
                        .child(Element::icon(IconKind::CheckBold, tokens.text_on_accent, 10.0));
                } else {
                    mark = mark.with_border(Border::new(1.0, tokens.border_strong));
                }
                mark
            }
            (None, Some(n)) => Element::text(
                format!("{n}."),
                TextStyle {
                    align: TextAlign::Right,
                    wrap: false,
                    ..base.clone()
                },
            )
            .with_style(LayoutStyle::default().min_w(14.0).shrink(0.0)),
            (None, None) => Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .w(5.0)
                        .h(5.0)
                        .margin(Edges::new(((line - 5.0) * 0.5).round(), 3.0, 0.0, 6.0))
                        .shrink(0.0),
                )
                .with_background(base.color)
                .with_radius(2.5),
        };
        Element::row(Role::ListItem)
            .with_label(blocks_text(&item.body))
            .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Start))
            .child(sign)
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
                    .child(body),
            )
    }

    fn paragraph(&self, content: &[Inline], key: &str, base: &TextStyle, copy: CopyState) -> Element {
        let mut pieces = Vec::new();
        self.inline(content, &TextSpan::new("", base), None, &mut pieces);
        let text = |spans: Vec<TextSpan>, key: String, copy: CopyState| {
            Element::rich_text(RichText::new(base, spans))
                .with_cursor(CursorKind::Text)
                .with_style(LayoutStyle::default().min_w(0.0))
                .with_selectable(Selectable {
                    key,
                    brk: copy.brk,
                    prefix: copy.prefix.first,
                    line_prefix: copy.prefix.rest,
                    blank_line: copy.prefix.blank,
                    suffix: String::new(),
                })
        };
        if let [Piece::Text(_)] = pieces[..] {
            if let Some(Piece::Text(spans)) = pieces.pop() {
                return text(spans, key.to_string(), copy);
            }
        }
        let mut column = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().min_w(0.0).gap(6.0).align(Align::Start));
        let mut copy = Some(copy);
        for (i, piece) in pieces.into_iter().enumerate() {
            column = column.child(match piece {
                Piece::Text(spans) => {
                    text(spans, format!("{key}/{i}"), copy.take().unwrap_or_default())
                }
                Piece::Image { src, alt, action } => self.image(&src, &alt, action),
            });
        }
        column
    }

    fn image(&self, src: &str, alt: &str, action: Option<UiAction>) -> Element {
        const MAX_HEIGHT: f32 = 400.0;
        let natural = self
            .view
            .image_size
            .and_then(|f| f(src))
            .unwrap_or(Size::new(640.0, 360.0));
        let k = (MAX_HEIGHT / natural.height.max(1.0)).min(1.0);
        let shown = Size::new(natural.width * k, natural.height * k);
        let action = action.or_else(|| {
            self.action(MdEvent::OpenImage {
                src: src.to_string(),
                alt: alt.to_string(),
            })
        });
        let image = Element::image(src, shown, ObjectFit::Contain)
            .with_style(LayoutStyle::default().max_w_full())
            .with_label(alt)
            .with_background(self.overlay(0.03, 0.03))
            .with_radius(8.0);
        match action {
            Some(action) => image.with_action(action),
            None => image,
        }
    }

    fn inline(
        &self,
        nodes: &[Inline],
        style: &TextSpan,
        link: Option<&UiAction>,
        out: &mut Vec<Piece>,
    ) {
        let tokens = self.tokens;
        let push = |out: &mut Vec<Piece>, span: TextSpan| match out.last_mut() {
            Some(Piece::Text(spans)) => spans.push(span),
            _ => out.push(Piece::Text(vec![span])),
        };
        let chip = |fill, border: Option<Color>, radius, pad_x| {
            Some(SpanChip {
                fill,
                border: border.map(|c| Border::new(1.0, c)),
                radius,
                pad_x,
            })
        };
        for node in nodes {
            match node {
                Inline::Text(text) => push(out, TextSpan { text: text.clone(), ..style.clone() }),
                Inline::Break => push(out, TextSpan { text: "\n".into(), ..style.clone() }),
                Inline::Code(code) => {
                    let code_size = if style.size <= 12.0 { 11.0 } else { 12.0 };
                    let mut span = TextSpan {
                        text: code.clone(),
                        font: FontKind::Mono,
                        size: style.size.min(code_size),
                        ..style.clone()
                    };
                    if style.chip.is_none() {
                        if style.href.is_none() {
                            span.color = tokens.text_primary;
                        }
                        span.chip = chip(tokens.inline_code_bg, None, 5.0, 5.0);
                    }
                    push(out, span);
                }
                Inline::Strong(content) => {
                    let color = if style.action.is_none() && style.href.is_none() {
                        tokens.text_strong
                    } else {
                        style.color
                    };
                    let style = TextSpan {
                        weight: FontWeight::SemiBold,
                        color,
                        ..style.clone()
                    };
                    self.inline(content, &style, link, out);
                }
                Inline::Emphasis(content) => {
                    let style = TextSpan { italic: true, ..style.clone() };
                    self.inline(content, &style, link, out);
                }
                Inline::Strike(content) => {
                    let style = TextSpan {
                        strike: true,
                        color: style.color.with_alpha(style.color.a * 0.72),
                        ..style.clone()
                    };
                    self.inline(content, &style, link, out);
                }
                Inline::Mention { text, everyone } => {
                    let (fill, color) = if *everyone {
                        (tokens.warning.with_alpha(0.18), tokens.warning)
                    } else {
                        (tokens.accent_soft, tokens.accent_text)
                    };
                    let span = TextSpan {
                        text: text.clone(),
                        size: style.size * 0.94,
                        weight: FontWeight::Medium,
                        color,
                        chip: chip(fill, None, 4.0, 5.0),
                        ..style.clone()
                    };
                    push(out, span);
                }
                Inline::Image { src, alt } => out.push(Piece::Image {
                    src: src.clone(),
                    alt: alt.clone(),
                    action: link.cloned(),
                }),
                Inline::Link { target, content } => {
                    let (event, href) = link_event(target);
                    let action = self.action(event);
                    let mut span = TextSpan {
                        color: tokens.accent_text,
                        action: action.clone(),
                        href: Some(href),
                        ..style.clone()
                    };
                    let ref_key = match target {
                        LinkTarget::Status(reference) => Some(reference.as_str()),
                        LinkTarget::Issue { key, .. } => Some(key.as_str()),
                        _ => None,
                    };
                    let mark = ref_key.and_then(|reference| {
                        let written = plain_text(content);
                        match self.view.statuses {
                            Some(marks) => marks(reference, &written),
                            None => lookup_default_status(reference, &written),
                        }
                    });
                    if let Some(mark) = mark {
                        if let Some(reference) = ref_key {
                            span.hover = Some(reference_hover(reference));
                        }
                        if mark.gone {
                            span.action = None;
                            span.href = None;
                        }
                        apply_status_mark(&mut span, mark, tokens);
                        push(out, span);
                        continue;
                    }
                    match target {
                        LinkTarget::Url(_) => span.underline = true,
                        LinkTarget::Issue { key, .. } => {
                            span.hover = Some(reference_hover(key));
                        }
                        LinkTarget::Anchor(_)
                        | LinkTarget::Status(_)
                        | LinkTarget::Artifact(_) => {}
                        LinkTarget::DomainChip(_) => {
                            span.size = 11.5;
                            span.color = tokens.text_secondary;
                            span.chip = chip(tokens.bg_surface_hover, None, 999.0, 6.0);
                        }
                        LinkTarget::File(_) => {
                            span.text = plain_text(content);
                            span.font = FontKind::Mono;
                            span.size = style.size.min(12.0);
                            span.weight = FontWeight::Medium;
                            let border = tokens.accent_color.with_alpha(0.28);
                            span.chip = chip(tokens.accent_soft, Some(border), 5.0, 5.5);
                            span.pill = Some(SpanPill {
                                lead: Some(PillLead::Icon {
                                    kind: IconKind::FileText,
                                    color: tokens.accent_text.with_alpha(0.85),
                                    size: 12.0,
                                }),
                                height: (span.size * 1.45).round() + 2.0,
                                suffix: String::new(),
                                suffix_color: Color::TRANSPARENT,
                                suffix_size: 11.0,
                            });
                            push(out, span);
                            continue;
                        }
                        LinkTarget::Action { .. } => {
                            span.size = 12.0;
                            span.weight = FontWeight::Medium;
                            span.color = tokens.text_primary;
                            span.chip = chip(tokens.bg_surface, Some(tokens.border_medium), 6.0, 10.0);
                        }
                    }
                    self.inline(content, &span, action.as_ref().or(link), out);
                }
            }
        }
    }

    fn state(&self) -> std::borrow::Cow<'_, MdViewState> {
        self.view
            .state
            .map_or_else(Default::default, std::borrow::Cow::Borrowed)
    }

    fn copy_action(&self, key: &str, code: &str) -> Option<UiAction> {
        self.view.events?;
        self.action(MdEvent::CopyCode {
            block: key.to_string(),
            code: code.to_string(),
        })
    }

    fn run_controls(&self, lang: &str, code: &str, key: &str) -> Vec<Element> {
        let Some(run) = self.view.run else {
            return Vec::new();
        };
        if validate_block(lang, code).is_err() {
            return Vec::new();
        }
        let action = |target| {
            self.action(MdEvent::RunCode {
                block: key.to_string(),
                lang: lang.to_string(),
                code: code.to_string(),
                target,
            })
        };
        let Some(local) = action(TerminalTarget::Local) else {
            return Vec::new();
        };
        let mut button = text_button("Run", local.clone(), self.tokens)
            .with_test_id(format!("run:{key}"))
            .with_focusable(true);
        if delivery_for(code) == BlockDelivery::Paste {
            button = button.with_tooltip("Opens a terminal and waits for Enter before running");
        }
        let mut controls = vec![button];
        let Some(worker) = run.worker else {
            return controls;
        };
        let Some(remote) = action(TerminalTarget::Worker {
            node_id: worker.node_id.clone(),
        }) else {
            return controls;
        };
        let menu_id = format!("run-menu:{key}");
        let toggle_id = format!("run-machine:{key}");
        let toggle = UiAction::Ui(UiCommand::TogglePopover {
            id: menu_id.clone(),
            anchor: AnchorTo::Node(toggle_id.clone()),
        });
        controls.push(
            text_button("▾", toggle, self.tokens)
                .with_test_id(toggle_id)
                .with_label("Choose where to run")
                .with_focusable(true),
        );
        let mut item = MenuItem::new(format!("run-worker:{key}"), worker.name.clone(), remote)
            .icon(IconKind::Server)
            .disabled(!worker.supported);
        if !worker.supported {
            item = item.hint("Update this worker");
        }
        let items = vec![
            MenuItem::new(format!("run-local:{key}"), "This Mac", local),
            item,
        ];
        controls.extend(menu(
            run.ui,
            &menu_id,
            Placement::default(),
            items,
            self.tokens,
        ));
        controls
    }

    fn code(&self, lang: &str, code: &str, key: &str, base: &TextStyle) -> Element {
        let state = self.state();
        let font_size = if base.size <= 12.0 { 11.0 } else { 12.5 };
        let base_line = if base.size <= 12.0 { 1.4 } else { 1.55 };
        let line_height = ((base.size * base.line_height) / font_size).max(base_line);
        CodeBlock {
            lang,
            code,
            expanded: state.expanded.contains(key),
            copied: state.copied.as_deref() == Some(key),
            scroll_x: state.scroll.get(key).copied().unwrap_or(0.0),
            font_size,
            line_height,
            on_copy: self.copy_action(key, code),
            on_toggle: self.action(MdEvent::ToggleBlock(key.to_string())),
            run: self.run_controls(lang, code, key),
            copy_prefix: self.take_copy().prefix,
            ..CodeBlock::new(key)
        }
        .view(self.tokens)
    }

    fn mermaid(&self, source: &str, closed: bool, key: &str) -> Element {
        let state = self.state();
        let diagram = self.view.mermaid.filter(|_| closed).and_then(|f| f(source));
        let show_source = state.expanded.contains(key);
        let mut actions = Vec::new();
        if !closed {
            actions.push(label("Streaming…", 11.0, FontWeight::Regular, self.tokens.text_muted));
        }
        if diagram.is_some() {
            if let Some(action) = self.action(MdEvent::ToggleBlock(key.to_string())) {
                let text = if show_source { "Diagram" } else { "Code" };
                actions.push(text_button(text, action, self.tokens));
            }
        }
        if let Some(action) = self.copy_action(key, source) {
            let copied = state.copied.as_deref() == Some(key);
            actions.push(text_button(if copied { "Copied ✓" } else { "Copy" }, action, self.tokens));
        }
        let body = match diagram.filter(|_| !show_source) {
            Some(diagram) => Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().padding(Edges::xy(12.0, 14.0)))
                .child(diagram),
            None => {
                let lines = code_lines(
                    key,
                    source,
                    0..usize::MAX,
                    None::<Language>,
                    "mermaid",
                    &self.take_copy().prefix,
                    self.tokens,
                );
                let offset = state.scroll.get(key).copied().unwrap_or(0.0);
                scroll_x(key, offset, lines, Edges::xy(12.0, 10.0))
            }
        };
        code_panel("mermaid", actions, body, self.tokens)
    }

    fn alert(&self, kind: AlertKind, body: &[Block], key: &str, base: &TextStyle) -> Element {
        let (title, icon, dark, light) = match kind {
            AlertKind::Note => ("Note", IconKind::Info, 0x60a5fa, 0x2563eb),
            AlertKind::Tip => ("Tip", IconKind::Lightbulb, 0x34d399, 0x059669),
            AlertKind::Important => ("Important", IconKind::MessageSquareWarning, 0xa78bfa, 0x7c3aed),
            AlertKind::Warning => ("Warning", IconKind::AlertTriangle, 0xfbbf24, 0xb45309),
            AlertKind::Caution => ("Caution", IconKind::OctagonAlert, 0xf87171, 0xdc2626),
        };
        let (dark, light) = (crate::code::hex(dark), crate::code::hex(light));
        let fg = self.themed(dark, light);
        let style = TextStyle {
            size: base.size * 0.93,
            line_height: 1.55,
            color: self.tokens.text_secondary,
            ..base.clone()
        };
        let outer = self.copy.borrow().prefix.rest.clone();
        let marker = format!("> [!{}]\n{outer}> ", title.to_uppercase());
        let content = self.with_prefix(&marker, "> ", BlockBreak::Paragraph, || self.container(body, key, &style));
        // why: markdown callouts are document content, not live error alerts for accessibility or dev auto-fix.
        Element::column(Role::Region)
            .with_label(format!("{title}: {}", blocks_text(body)))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 10.0))
                    .gap(5.0),
            )
            .with_background(dark.with_alpha(0.08))
            .with_border(Border::new(1.0, dark.with_alpha(0.28)))
            .with_radius(8.0)
            .child(
                hstack(6.0)
                    .child(Element::icon(icon, fg, 14.0))
                    .child(
                        label(title, 12.0, FontWeight::SemiBold, fg).with_letter_spacing_em(0.01),
                    ),
            )
            .child(content)
    }

    fn table(
        &self,
        align: &[CellAlign],
        head: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        key: &str,
        base: &TextStyle,
    ) -> Element {
        let CopyState { prefix, brk } = self.take_copy();
        let (first, rest) = (&prefix.first, &prefix.rest);
        let columns = head.len();
        let rule: String = align
            .iter()
            .map(|a| match a {
                CellAlign::Left => " --- |",
                CellAlign::Center => " :-: |",
                CellAlign::Right => " --: |",
            })
            .collect();
        let cells = |r: usize, row: &[Vec<Inline>]| -> Vec<Element> {
            row.iter()
                .enumerate()
                .map(|(c, content)| {
                    let style = TextStyle {
                        size: if base.size <= 12.0 { 11.0 } else { 12.5 },
                        line_height: base.line_height,
                        align: match align[c] {
                            CellAlign::Left => TextAlign::Left,
                            CellAlign::Center => TextAlign::Center,
                            CellAlign::Right => TextAlign::Right,
                        },
                        weight: if r == 0 {
                            FontWeight::SemiBold
                        } else {
                            FontWeight::Regular
                        },
                        color: if r == 0 {
                            self.tokens.text_strong
                        } else {
                            base.color
                        },
                        ..base.clone()
                    };
                    let mut el = self.paragraph(content, &format!("{key}/{r}/{c}"), &style, CopyState::default());
                    if let roger_layout::ElementKind::RichText {
                        select: Some(select),
                        ..
                    } = &mut el.kind
                    {
                        let select = std::sync::Arc::make_mut(select);
                        select.brk = match (r, c) {
                            (0, 0) => brk,
                            (_, 0) => BlockBreak::Line,
                            _ => BlockBreak::Cell,
                        };
                        if c == 0 {
                            select.blank_line.clone_from(&prefix.blank);
                            select.prefix = format!("{}| ", if r == 0 { first } else { rest });
                        }
                        if c + 1 == columns {
                            select.suffix = if r == 0 {
                                format!(" |\n{rest}|{rule}")
                            } else {
                                " |".into()
                            };
                        }
                    }
                    el
                })
                .collect()
        };
        let body = rows.iter().enumerate().map(|(r, row)| cells(r + 1, row)).collect();
        table(cells(0, head), body, self.tokens)
    }

    fn carousel(&self, slides: &[Slide], key: &str, base: &TextStyle) -> Element {
        let tokens = self.tokens;
        if slides.is_empty() {
            return Element::container(Role::Region);
        }
        let count = slides.len();
        let active = self.state().slides.get(key).copied().unwrap_or(0).min(count - 1);
        let content = match &slides[active] {
            Slide::Image { src, alt } => {
                let mut figure = Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(6.0).align(Align::Start))
                    .child(self.image(src, alt, None));
                if !alt.is_empty() {
                    let caption = TextStyle {
                        size: 12.0,
                        line_height: 1.45,
                        color: tokens.text_secondary,
                        ..base.clone()
                    };
                    figure = figure.child(Element::text(alt.clone(), caption));
                }
                figure
            }
            Slide::Blocks(blocks) => self.stack(blocks, &format!("{key}/{active}"), base, self.view.gap),
        };
        let mut panel = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().clip())
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(10.0)
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().p(10.0))
                    .child(content),
            );
        if count == 1 {
            return panel;
        }
        let goto = |index: usize| {
            self.action(MdEvent::ShowSlide {
                block: key.to_string(),
                index,
            })
        };
        let step = |text: &str, index: usize| goto(index).map(|a| text_button(text, a, tokens));
        let mut dots = hstack(5.0);
        for i in 0..count {
            let mut dot = Element::container(Role::Button)
                .with_label(format!("Go to slide {}", i + 1))
                .with_selected(i == active)
                .with_style(
                    LayoutStyle::default()
                        .w(if i == active { 16.0 } else { 7.0 })
                        .h(7.0)
                        .shrink(0.0),
                )
                .with_background(if i == active {
                    tokens.accent_color
                } else {
                    tokens.border_medium
                })
                .with_radius(3.5);
            if let Some(action) = goto(i) {
                dot = dot.with_action(action);
            }
            dots = dots.child(dot);
        }
        panel = panel.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_radii(roger_core::CornerRadii {
                    br: 9.0,
                    bl: 9.0,
                    ..roger_core::CornerRadii::zero()
                })
                .children(step("‹ Prev", (active + count - 1) % count))
                .child(spacer())
                .child(dots)
                .child(label(
                    format!("{} / {count}", active + 1),
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(spacer())
                .children(step("Next ›", (active + 1) % count)),
        );
        panel
    }
}

fn collect_block_inlines(blocks: &[Block], out: &mut Vec<Inline>) {
    for block in blocks {
        if !out.is_empty() {
            out.push(Inline::Break);
        }
        match block {
            Block::Paragraph(inlines) | Block::Heading { content: inlines, .. } => {
                out.extend(inlines.iter().cloned());
            }
            Block::Code { code, .. } => out.push(Inline::Code(code.clone())),
            Block::Quote(body) | Block::Alert { body, .. } => {
                collect_block_inlines(body, out);
            }
            Block::List { items, .. } => {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(Inline::Break);
                    }
                    collect_block_inlines(&item.body, out);
                }
            }
            Block::Rule | Block::Mermaid { .. } | Block::Carousel(_) | Block::Table { .. } => {}
        }
    }
}

fn block_margins(block: &Block, gap: f32) -> (f32, f32) {
    match block {
        Block::Paragraph(_) | Block::List { .. } => (0.0, gap),
        Block::Heading { level: 2 | 3, .. } => (gap * 1.8, gap * 0.6),
        Block::Heading { .. } => (gap, gap * 0.4),
        Block::Code { .. } | Block::Mermaid { .. } | Block::Quote(_) | Block::Table { .. } => {
            (gap * 0.4, gap * 1.2)
        }
        Block::Rule | Block::Alert { .. } | Block::Carousel(_) => (gap * 0.8, gap * 0.8),
    }
}

fn link_event(target: &LinkTarget) -> (MdEvent, String) {
    match target {
        LinkTarget::Url(href) | LinkTarget::DomainChip(href) => {
            (MdEvent::OpenUrl(href.clone()), href.clone())
        }
        LinkTarget::Issue { href, .. } => (MdEvent::OpenUrl(href.clone()), href.clone()),
        LinkTarget::Anchor(id) => (MdEvent::ShowAnchor(id.clone()), format!("#{id}")),
        LinkTarget::File(file) => (
            MdEvent::OpenFile {
                path: file.path.clone(),
                line_start: file.line_start,
                line_end: file.line_end,
            },
            file.href.clone(),
        ),
        LinkTarget::Action { name, arg } => (
            MdEvent::RunAction {
                name: name.clone(),
                arg: arg.clone(),
            },
            format!("roger-action:{name}:{arg}"),
        ),
        LinkTarget::Status(target) => {
            (MdEvent::OpenStatus(target.clone()), format!("status:{target}"))
        }
        LinkTarget::Artifact(target) => {
            (MdEvent::OpenArtifact(target.clone()), format!("artifact:{target}"))
        }
    }
}
