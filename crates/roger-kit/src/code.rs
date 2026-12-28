use crate::primitives::{label, spacer};
use roger_core::{
    BlockBreak, Border, Color, CornerRadii, CursorKind, Edges, FontKind, FontWeight, ResolvedTokens, RichText,
    Role, Selectable, SpanChip, TextAlign, TextSpan, TextStyle, ThemeMode, UiAction,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_text::diff::{prepare_diff, DiffLineKind, DiffRow};
use roger_text::highlight::{highlight, Language, Token, TokenKind};
use std::ops::Range;

pub const COLLAPSED_LINES: usize = 24;
pub const DIFF_ROW_HEIGHT: f32 = 18.0;

/// why: chunked paint commands let clipped parts of a long block be skipped whole.
const CHUNK_LINES: usize = 40;

pub(crate) const fn hex(v: u32) -> Color {
    Color::rgb(
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    )
}

const fn hex_a(v: u32, a: f32) -> Color {
    let c = hex(v);
    Color::rgba(c.r, c.g, c.b, a)
}

fn pick(tokens: &ResolvedTokens, dark: Color, light: Color) -> Color {
    match tokens.theme {
        ThemeMode::Dark => dark,
        ThemeMode::Light => light,
    }
}

pub fn token_color(kind: TokenKind, tokens: &ResolvedTokens) -> Color {
    let (dark, light) = match kind {
        TokenKind::Keyword => (0x569cd6, 0xcf222e),
        TokenKind::String => (0xce9178, 0x0a3069),
        TokenKind::Number => (0xb5cea8, 0x0550ae),
        TokenKind::Comment => (0x6a9955, 0x6e7781),
        TokenKind::Function => (0xdcdcaa, 0x8250df),
        TokenKind::Type => (0x4ec9b0, 0x953800),
        TokenKind::Attribute => (0x9cdcfe, 0x0550ae),
        TokenKind::Meta => (0xc586c0, 0x116329),
        TokenKind::Inserted => return tokens.success,
        TokenKind::Deleted => return tokens.danger,
        TokenKind::Hunk => return tokens.accent_text,
    };
    pick(tokens, hex(dark), hex(light))
}

fn mono(size: f32, line_height: f32, color: Color, wrap: bool) -> TextStyle {
    TextStyle {
        font: FontKind::Mono,
        size,
        weight: FontWeight::Regular,
        line_height,
        color,
        align: TextAlign::Left,
        wrap,
    }
}

fn push_code_spans(
    line: &str,
    colors: &[Token],
    marks: &[Range<usize>],
    mark: Option<SpanChip>,
    style: &TextStyle,
    tokens: &ResolvedTokens,
    out: &mut Vec<TextSpan>,
) {
    let mut at = 0;
    while at < line.len() {
        let color = colors.iter().find(|t| t.range.end > at);
        let marked = marks.iter().find(|m| m.end > at);
        let mut end = line.len();
        let mut span = TextSpan::new("", style);
        if let Some(token) = color {
            if token.range.start <= at {
                end = end.min(token.range.end);
                span.color = token_color(token.kind, tokens);
                span.italic = token.kind == TokenKind::Comment;
            } else {
                end = end.min(token.range.start);
            }
        }
        if let Some(range) = marked {
            if range.start <= at {
                end = end.min(range.end);
                span.chip = mark;
            } else {
                end = end.min(range.start);
            }
        }
        span.text = line[at..end].to_string();
        out.push(span);
        at = end;
    }
}

#[derive(Debug, Clone, Default)]
pub struct CopyPrefix {
    pub blank: String,
    pub first: String,
    pub rest: String,
}

pub fn code_lines(
    key: &str,
    code: &str,
    lines: Range<usize>,
    language: Option<Language>,
    fence: &str,
    copy: &CopyPrefix,
    tokens: &ResolvedTokens,
) -> Element {
    code_lines_sized(key, code, lines, language, fence, copy, 12.5, 1.55, tokens)
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub(crate) fn code_lines_sized(
    key: &str,
    code: &str,
    lines: Range<usize>,
    language: Option<Language>,
    fence: &str,
    copy: &CopyPrefix,
    size: f32,
    line_height: f32,
    tokens: &ResolvedTokens,
) -> Element {
    let style = mono(size, line_height, tokens.text_primary, false);
    let colors = language.map(|l| highlight(code, l));
    let source: Vec<&str> = code.split('\n').collect();
    let end = lines.end.min(source.len());
    let mut column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().shrink(0.0).align(Align::Start));
    let mut from = lines.start.min(end);
    while from < end {
        let to = (from + CHUNK_LINES).min(end);
        let mut spans = Vec::new();
        for (i, line) in source.iter().enumerate().take(to).skip(from) {
            let line_colors = colors.as_ref().and_then(|c| c.get(i)).map_or(&[][..], Vec::as_slice);
            push_code_spans(line, line_colors, &[], None, &style, tokens, &mut spans);
            if i + 1 < to {
                spans.push(TextSpan::new("\n", &style));
            }
        }
        // why: an empty rich text has no line, which would collapse a blank chunk.
        if spans.is_empty() {
            spans.push(TextSpan::new(" ", &style));
        }
        let select = Selectable {
            key: format!("{key}/{from}"),
            brk: if from == lines.start {
                BlockBreak::Paragraph
            } else {
                BlockBreak::Line
            },
            prefix: if from == lines.start {
                format!("{}```{fence}\n{}", copy.first, copy.rest)
            } else {
                copy.rest.clone()
            },
            line_prefix: copy.rest.clone(),
            blank_line: copy.blank.clone(),
            suffix: if to == end {
                format!("\n{}```", copy.rest)
            } else {
                String::new()
            },
        };
        let text = Element::rich_text(RichText::new(&style, spans)).with_selectable(select);
        column = column.child(text);
        from = to;
    }
    column
}

pub(crate) fn text_button(text: &str, action: UiAction, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Button)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .min_h(24.0)
                .padding(Edges::xy(10.0, 2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(pick(tokens, hex_a(0xffffff, 0.08), hex_a(0, 0.06)))
        .with_radius(6.0)
        .with_action(action)
        .child(label(text, 11.0, FontWeight::Medium, tokens.text_primary))
}

pub(crate) fn code_panel(
    lang: &str,
    actions: Vec<Element>,
    body: Element,
    tokens: &ResolvedTokens,
) -> Element {
    let pill = Element::row(Role::Region)
        .with_style(LayoutStyle::row().padding(Edges::xy(7.0, 1.0)).shrink(0.0))
        .with_background(tokens.bg_surface_hover)
        .with_radius(999.0)
        .child(
            Element::text(
                lang.to_lowercase(),
                mono(10.5, 1.4, tokens.text_secondary, false),
            )
            .with_letter_spacing_em(0.02),
        );
    Element::column(Role::CodeBlock)
        .with_label(lang)
        .with_style(LayoutStyle::column().w_full().clip())
        .with_background(pick(tokens, hex(0x141414), hex(0xf4f4f5)))
        .with_radius(9.0)
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .with_background(pick(tokens, hex_a(0xffffff, 0.04), hex(0xe4e4e7)))
                .with_radii(CornerRadii {
                    tl: 9.0,
                    tr: 9.0,
                    ..CornerRadii::zero()
                })
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_h(30.0)
                                .padding(Edges::new(3.0, 6.0, 3.0, 10.0))
                                .gap(6.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .child(pill)
                        .child(spacer())
                        .children(actions),
                )
                .child(
                    Element::container(Role::Separator)
                        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                        .with_background(pick(tokens, hex_a(0xffffff, 0.07), hex_a(0, 0.08))),
                ),
        )
        .child(body)
}

pub struct CodeBlock<'a> {
    pub key: &'a str,
    pub lang: &'a str,
    pub code: &'a str,
    pub expanded: bool,
    pub copied: bool,
    pub scroll_x: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub on_copy: Option<UiAction>,
    pub on_toggle: Option<UiAction>,
    pub run: Vec<Element>,
    pub copy_prefix: CopyPrefix,
}

impl<'a> CodeBlock<'a> {
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            lang: "",
            code: "",
            expanded: false,
            copied: false,
            scroll_x: 0.0,
            font_size: 12.5,
            line_height: 1.55,
            on_copy: None,
            on_toggle: None,
            run: Vec::new(),
            copy_prefix: CopyPrefix::default(),
        }
    }

    pub fn view(self, tokens: &ResolvedTokens) -> Element {
        let total = self.code.split('\n').count();
        let collapsible = total > COLLAPSED_LINES && self.on_toggle.is_some();
        let shown = if collapsible && !self.expanded {
            COLLAPSED_LINES
        } else {
            total
        };
        let lines = code_lines_sized(
            self.key,
            self.code,
            0..shown,
            Language::from_fence(self.lang),
            self.lang,
            &self.copy_prefix,
            self.font_size,
            self.line_height,
            tokens,
        );
        let copy = self.on_copy.map(|action| {
            let text = if self.copied { "Copied ✓" } else { "Copy" };
            text_button(text, action, tokens)
        });
        let lang = if self.lang.is_empty() { "code" } else { self.lang };
        let body = scroll_x(self.key, self.scroll_x, lines, Edges::xy(12.0, 10.0));
        let actions = self.run.into_iter().chain(copy).collect();
        let panel = code_panel(lang, actions, body, tokens);
        match self.on_toggle.filter(|_| collapsible) {
            Some(action) => {
                let text = if self.expanded {
                    "Show less".to_string()
                } else {
                    format!("Show all {total} lines")
                };
                panel.child(
                    Element::row(Role::Button)
                        .with_label(text.clone())
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_h(28.0)
                                .align(Align::Center)
                                .justify(roger_layout::Justify::Center)
                                .shrink(0.0),
                        )
                        .with_border(Border::new(1.0, tokens.border_subtle))
                        .with_action(action)
                        .child(label(text, 12.0, FontWeight::Medium, tokens.accent_text)),
                )
            }
            None => panel,
        }
    }
}

pub(crate) fn scroll_x(key: &str, offset: f32, content: Element, padding: Edges) -> Element {
    Element::column(Role::Region)
        .with_test_id(format!("{key}/view"))
        .with_cursor(CursorKind::Text)
        .with_style(LayoutStyle::column().w_full().clip().align(Align::Start))
        .child(
            Element::column(Role::Region)
                .with_test_id(format!("{key}/content"))
                .with_cursor(CursorKind::Text)
                .with_style(
                    LayoutStyle::column()
                        .shrink(0.0)
                        .padding(padding)
                        .margin(Edges::new(0.0, 0.0, 0.0, -offset)),
                )
                .child(content),
        )
}

struct DiffColors {
    row: Color,
    gutter: Color,
    number: Color,
    sign: Color,
    word: Color,
}

fn diff_colors(kind: DiffLineKind, tokens: &ResolvedTokens) -> DiffColors {
    let same = |c: Color| (c, c);
    let ((row, row_l), (gutter, gutter_l), (number, number_l), (sign, sign_l), (word, word_l)) =
        match kind {
            DiffLineKind::Added => (
                (hex_a(0x2ea043, 0.16), hex(0xe6ffec)),
                (hex_a(0x2ea043, 0.22), hex(0xccffd8)),
                (hex(0x68c97a), hex(0x1a7f37)),
                (hex(0x3fb950), hex(0x1a7f37)),
                (hex_a(0x3fb950, 0.36), hex(0xabf2bc)),
            ),
            DiffLineKind::Removed => (
                (hex_a(0xf85149, 0.16), hex(0xffebe9)),
                (hex_a(0xf85149, 0.22), hex(0xffd7d5)),
                (hex(0xe67c76), hex(0xcf222e)),
                (hex(0xf85149), hex(0xcf222e)),
                (hex_a(0xf85149, 0.38), hex_a(0xff8182, 0.4)),
            ),
            DiffLineKind::Hunk => (
                (hex_a(0x388bfd, 0.11), hex(0xddf4ff)),
                (hex_a(0x388bfd, 0.18), hex(0xb6e3ff)),
                (hex(0x79b8ff), hex(0x0969da)),
                (hex(0x79b8ff), hex(0x0969da)),
                same(Color::TRANSPARENT),
            ),
            DiffLineKind::FileHeader | DiffLineKind::Context => (
                (hex(0x141519), Color::WHITE),
                (hex(0x141519), Color::WHITE),
                (hex(0x828b99), hex(0x656d76)),
                same(Color::TRANSPARENT),
                same(Color::TRANSPARENT),
            ),
        };
    DiffColors {
        row: pick(tokens, row, row_l),
        gutter: pick(tokens, gutter, gutter_l),
        number: pick(tokens, number, number_l),
        sign: pick(tokens, sign, sign_l),
        word: pick(tokens, word, word_l),
    }
}

fn diff_row(key: &str, row: &DiffRow, wrap: bool, tokens: &ResolvedTokens) -> Element {
    let colors = diff_colors(row.line.kind, tokens);
    let code_color = pick(tokens, hex(0xd4d8e0), hex(0x1f2328));
    let is_code = matches!(
        row.line.kind,
        DiffLineKind::Added | DiffLineKind::Removed | DiffLineKind::Context
    );
    let is_note = row.line.text.starts_with('\\');
    let style = TextStyle {
        weight: if row.line.kind == DiffLineKind::FileHeader {
            FontWeight::SemiBold
        } else {
            FontWeight::Regular
        },
        ..mono(
            11.5,
            DIFF_ROW_HEIGHT / 11.5,
            if row.line.kind == DiffLineKind::Hunk {
                colors.number
            } else if is_note {
                tokens.text_muted
            } else {
                code_color
            },
            wrap,
        )
    };
    let number = |n: Option<u32>| {
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w(38.0).padding(Edges::xy(7.0, 0.0)).shrink(0.0))
            .with_background(colors.gutter)
            .child(
                Element::text(
                    n.map(|n| n.to_string()).unwrap_or_default(),
                    TextStyle {
                        color: colors.number,
                        align: TextAlign::Right,
                        wrap: false,
                        ..style.clone()
                    },
                )
                .with_style(LayoutStyle::default().grow(1.0)),
            )
    };
    let mark = SpanChip {
        fill: colors.word,
        border: None,
        radius: 2.0,
        pad_x: 0.0,
    };
    let mut spans = Vec::new();
    push_code_spans(row.code(), &row.tokens, &row.words, Some(mark), &style, tokens, &mut spans);
    if spans.is_empty() {
        spans.push(TextSpan::new(" ", &style));
    }
    let text = Element::rich_text(RichText::new(&style, spans))
        .with_selectable(Selectable {
            key: key.to_string(),
            brk: BlockBreak::Line,
            ..Selectable::default()
        })
        .with_style(
            LayoutStyle::default()
                .grow(1.0)
                .shrink(if wrap { 1.0 } else { 0.0 })
                .min_w(0.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 4.0)),
        );
    let mut el = Element::row(Role::Region)
        .with_style(LayoutStyle::row().min_w(0.0).shrink(0.0))
        .with_background(colors.row);
    if row.line.kind == DiffLineKind::FileHeader {
        el = el.with_background(tokens.bg_surface);
        return el.child(
            Element::container(Role::Region).with_style(LayoutStyle::default().w(8.0).shrink(0.0)),
        )
        .child(text);
    }
    if row.line.kind == DiffLineKind::Hunk {
        let hunk_gutter = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(76.0)
                    .shrink(0.0)
                    .align(Align::Center)
                    .justify(roger_layout::Justify::Center),
            )
            .with_background(colors.gutter)
            .child(Element::text(
                "···",
                TextStyle {
                    color: colors.number,
                    size: 11.0,
                    align: TextAlign::Center,
                    wrap: false,
                    ..style.clone()
                },
            ));
        let sign_gap = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(18.0).shrink(0.0));
        return el.child(hunk_gutter).child(sign_gap).child(text);
    }
    let sign = match row.line.kind {
        DiffLineKind::Added => "+",
        DiffLineKind::Removed => "-",
        _ => "",
    };
    el = el.child(number(row.line.old_line)).child(number(row.line.new_line));
    if is_code {
        el = el.child(
            Element::text(
                sign,
                TextStyle {
                    color: colors.sign,
                    weight: FontWeight::SemiBold,
                    align: TextAlign::Center,
                    wrap: false,
                    ..style.clone()
                },
            )
            .with_style(LayoutStyle::default().w(18.0).shrink(0.0)),
        );
    }
    el.child(text)
}

pub fn diff_rows(
    key: &str,
    rows: &[DiffRow],
    range: Range<usize>,
    wrap: bool,
    tokens: &ResolvedTokens,
) -> Vec<Element> {
    range
        .filter_map(|i| Some(diff_row(&format!("{key}/{i}"), rows.get(i)?, wrap, tokens)))
        .collect()
}

pub fn diff_view(unified_diff: &str, tokens: &ResolvedTokens) -> Element {
    let rows = prepare_diff(unified_diff);
    let mut elements = diff_rows("diff", &rows, 0..rows.len(), true, tokens);
    let r = tokens.radius_md - 1.0;
    let mut round = |at: Option<usize>, tl: f32, bl: f32| {
        if let Some(row) = at.and_then(|i| elements.get_mut(i)) {
            row.radii = CornerRadii {
                tl: row.radii.tl.max(tl),
                tr: row.radii.tr.max(tl),
                br: row.radii.br.max(bl),
                bl: row.radii.bl.max(bl),
            };
            if let Some(gutter) = row.children.first_mut() {
                gutter.radii = CornerRadii {
                    tl,
                    bl,
                    ..CornerRadii::zero()
                };
            }
        }
    };
    round(Some(0), r, 0.0);
    round(rows.len().checked_sub(1), 0.0, r);
    Element::column(Role::CodeBlock)
        .with_label("diff")
        .with_style(LayoutStyle::column().w_full().clip())
        .with_background(pick(tokens, hex(0x141519), Color::WHITE))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .children(elements)
}
