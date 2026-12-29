use crate::features::widgets::{empty_state, loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, BlockBreak, Border, Color, CornerRadii, CursorKind, DiffAction, Ease, Edges,
    FontKind, FontWeight, IconKind, ResolvedTokens, RichText, Role, ScrollAxis, Selectable,
    SpanChip, TextAlign, TextSpan, TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{badge, code, label, menu, mono_line, virtual_list, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle, Placement};
use roger_protocol::{OrchTask, ReviewCommand, ReviewTier};
use roger_state::features::diff::{DiffDoc, DiffItem, DIFF_LIST};
use roger_state::logic::review::change_guide::{split_path, tier_label, DiffTierFilter};
use roger_state::logic::review::diff::{
    diff_stat_blocks, DiffHunk, DiffLineKind, DiffStatBlock, ParsedDiffFile,
};
use roger_text::highlight::{highlight_line, Language, Token, TokenKind};
use std::ops::Range;

const JUMP: &str = "diff-jump";
const CHARACTER: f32 = 7.0;
const GUTTERS: f32 = 120.0;
const LARGE_DIFF_FILE_COUNT: usize = 15;

const fn hex(v: u32) -> Color {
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

fn pick(theme: ThemeMode, dark: Color, light: Color) -> Color {
    match theme {
        ThemeMode::Dark => dark,
        ThemeMode::Light => light,
    }
}

fn diff_border_color(theme: ThemeMode) -> Color {
    pick(theme, Color::rgba(1.0, 1.0, 1.0, 0.09), hex(0xd0d7de))
}

fn diff_token_color(kind: TokenKind, tokens: &ResolvedTokens) -> Color {
    let (dark, light) = match kind {
        TokenKind::Keyword => (0x569cd6, 0xb31d28),
        TokenKind::String => (0xce9178, 0x0a3069),
        TokenKind::Number => (0xb5cea8, 0x0550ae),
        TokenKind::Comment => (0x6a9955, 0x57606a),
        TokenKind::Function => (0xdcdcaa, 0x6639ba),
        TokenKind::Type => (0x4ec9b0, 0x953800),
        TokenKind::Attribute => (0x9cdcfe, 0x0550ae),
        TokenKind::Meta => (0xc586c0, 0x6639ba),
        TokenKind::Inserted => return tokens.success,
        TokenKind::Deleted => return tokens.danger,
        TokenKind::Hunk => return tokens.accent_text,
    };
    pick(tokens.theme, hex(dark), hex(light))
}

pub fn header_meta(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let tokens = ctx.tokens;
    let Some(diff) = ctx
        .state
        .task_diffs
        .get(&task.id)
        .filter(|d| d.available && !d.files.is_empty())
    else {
        return Vec::new();
    };
    let branch = diff.branch.as_deref().unwrap_or("HEAD");
    let summary = diff.summary.as_str();
    let tip = if summary.is_empty() {
        branch.to_string()
    } else {
        format!("{branch} — {summary}")
    };
    let mut meta = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .max_w(220.0)
                .margin(Edges::new(0.0, 2.0, 0.0, 0.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0)
                .min_w(0.0)
                .clip(),
        )
        .with_tooltip(tip)
        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
        .child(
            text_line(branch, tokens.size_2xs, tokens.text_muted)
                .ellipsis()
                .with_test_id("inspector-diff-branch"),
        );
    if !summary.is_empty() {
        meta = meta
            .child(text_line("·", tokens.size_2xs, tokens.text_muted.with_alpha(0.6)))
            .child(
                mono_line(summary, tokens.size_2xs, tokens.text_muted)
                    .ellipsis()
                    .with_test_id("inspector-diff-summary"),
            );
    }
    vec![meta]
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let command = ReviewCommand::Diff {
        task_id: task.id.clone(),
    };
    let retry = || {
        small_button(
            ctx,
            "diff-retry",
            "Retry",
            ButtonVariant::Secondary,
            None,
            DiffAction::Refresh(task.id.clone()).into(),
        )
    };
    let Some(diff) = state.task_diffs.get(&task.id) else {
        return match state.load_error(command) {
            Some(error) => empty_state(ctx, "diff-error", "Couldn't load the diff", error, vec![retry()]),
            None if state.connection.is_live() => loading(ctx, "diff-loading", "Loading diff"),
            None => empty_state(
                ctx,
                "diff-unavailable",
                "No git repository detected for this task.",
                "",
                Vec::new(),
            ),
        };
    };
    let error = diff.error.as_deref().filter(|e| !e.is_empty());
    if !diff.available || error.is_some() {
        let message = error.unwrap_or("No git repository detected for this task.");
        return empty_state(ctx, "diff-unavailable", message, "", vec![retry()]);
    }
    let Some(doc) = state.diff_doc(&task.id).filter(|doc| !doc.files.is_empty()) else {
        return empty_state(
            ctx,
            "diff-clean",
            "Working tree is clean — no changes.",
            "",
            Vec::new(),
        );
    };

    let scope = state.diff_scope(&task.id, &doc);
    let items = state.diff_items_cached(&task.id, &doc);
    let show_review_toggle = false;
    let show_toolbar = show_review_toggle || scope.len() > LARGE_DIFF_FILE_COUNT;
    let show_tier_bar = show_toolbar && !doc.guide.is_empty();
    let mut body = Element::column(Role::Region)
        .with_test_id("inspector-diff")
        .with_label("Diff")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .clip(),
        )
        .children(filter_bar(ctx, task, diff.files.len()));
    if show_tier_bar {
        body = body.child(tier_bar(ctx, &scope, &items));
    }
    if show_toolbar && !items.is_empty() {
        body = body.child(toolbar(
            ctx,
            task,
            &doc,
            &scope,
            diff.truncated,
            &items,
            show_review_toggle,
        ));
    }
    if items.is_empty() {
        let message = if scope.is_empty() {
            "No changed files match this filter."
        } else {
            "Nothing left to review here. Switch to All to see every file."
        };
        return body.child(empty_state(
            ctx,
            "diff-filtered-empty",
            message,
            "",
            Vec::new(),
        ));
    }

    let wrap = state.features.diff.wrap;
    let mut list = virtual_list(
        ctx.ui,
        DIFF_LIST,
        items.len(),
        code::DIFF_ROW_HEIGHT,
        ctx.tokens,
        |index| row(ctx, task, &doc, &items, index, show_review_toggle),
    );
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::new(
        if show_toolbar || show_tier_bar {
            0.0
        } else {
            12.0
        },
        20.0,
        28.0,
        20.0,
    );
    if !wrap {
        list = roger_kit::scroll_axis(list, ScrollAxis::Both);
    }
    body = body.child(
        list.with_label("Changed files")
            .selection_region(DIFF_LIST),
    );
    if show_toolbar {
        body = body.children(jump_menu(ctx, task, &doc));
    }
    body
}

fn filter_bar(ctx: &RenderCtx<'_>, task: &OrchTask, files: usize) -> Option<Element> {
    let filter = ctx.state.diff_filter(&task.id)?;
    let tokens = ctx.tokens;
    let label = if filter.label.is_empty() {
        "domain"
    } else {
        &filter.label
    };
    let noun = if files == 1 { "file" } else { "files" };
    let said = format!(
        "Filtered to {label} · {} of {files} {noun}",
        filter.paths.len()
    );
    Some(
        Element::row(Role::Region)
            .with_test_id("diff-filter-bar")
            .with_label(said.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .shrink(0.0)
                    .px(12.0)
                    .py(6.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(tokens.accent_soft)
            .child(text_line(said, tokens.size_xs, tokens.text_secondary).ellipsis())
            .child(roger_kit::spacer())
            .child(small_button(
                ctx,
                "diff-filter-clear",
                "Show all files",
                ButtonVariant::Secondary,
                None,
                DiffAction::ClearFilter.into(),
            )),
    )
}

fn tier_bar(ctx: &RenderCtx<'_>, scope: &[usize], items: &[DiffItem]) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let total = scope.len();
    let shown = items
        .iter()
        .filter(|item| matches!(item, DiffItem::File(_)))
        .count();
    let mut group = Element::row(Role::TabList)
        .with_label("Filter files by review priority")
        .with_style(LayoutStyle::row().gap(2.0).shrink(0.0))
        .arrow_navigation(true);
    for (index, filter) in DiffTierFilter::ALL.iter().enumerate() {
        let selected = state.features.diff.tier() == *filter;
        group = group.child(
            small_button(
                ctx,
                &format!("diff-tier-{index}"),
                filter.label(),
                if selected {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                },
                None,
                DiffAction::SetTier(index).into(),
            )
            .with_selected(selected)
            .with_tooltip(filter.hint()),
        );
    }
    let mut bar = Element::row(Role::Region)
        .with_test_id("diff-tier-bar")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(10.0, 20.0, 6.0, 20.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .child(group);
    if shown < total {
        bar = bar.child(text_line(
            format!("{} hidden", total - shown),
            tokens.size_xs,
            tokens.text_muted,
        ));
    }
    bar
}

fn toolbar(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    doc: &DiffDoc,
    scope: &[usize],
    truncated: bool,
    items: &[DiffItem],
    show_review_toggle: bool,
) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let total = scope.len();
    let reviewed = if show_review_toggle {
        scope
            .iter()
            .filter(|&&i| state.features.diff.is_reviewed(&task.id, doc.path(i)))
            .count()
    } else {
        0
    };

    let mut bar = Element::row(Role::Region)
        .with_test_id("diff-toolbar")
        .with_label("Diff review")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(36.0)
                .min_w(0.0)
                .shrink(0.0)
                .padding(Edges::xy(8.0, 6.0))
                .gap(8.0)
                .align(Align::Center)
                .wrapping(),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_md);

    if show_review_toggle {
        let count = format!("{reviewed} / {total} reviewed");
        bar = bar
            .child(
                text_line(count, tokens.size_xs, tokens.text_secondary)
                    .with_test_id("diff-reviewed-count"),
            )
            .child(progress(ctx, reviewed, total));
    }
    if truncated {
        bar = bar.child(
            badge("Truncated at 200 KB", Tone::Warning, tokens)
                .with_tooltip("The diff exceeded the 200 KB display limit"),
        );
    }
    bar = bar.child(roger_kit::spacer());

    let has_open = items
        .iter()
        .any(|item| matches!(item, DiffItem::Line { line: None, .. } | DiffItem::Notice(_)));
    let set_all = |expanded| DiffAction::SetAllExpanded {
        task_id: task.id.clone(),
        expanded,
    };
    let all_open = state.diff_all_expanded(&task.id, doc, scope);
    let wrap = state.features.diff.wrap;
    let bar = bar
        .child(
            small_button(
                ctx,
                "diff-jump-button",
                "Jump to file…",
                ButtonVariant::Secondary,
                None,
                UiAction::Ui(UiCommand::TogglePopover {
                    id: JUMP.into(),
                    anchor: AnchorTo::Node("diff-jump-button".into()),
                }),
            )
            .with_tooltip("Jump to file (j / k for next / previous)"),
        )
        .child(
            small_button(
                ctx,
                "diff-collapse-all",
                "Collapse all",
                ButtonVariant::Ghost,
                Some(IconKind::ChevronsDownUp),
                set_all(false).into(),
            )
            .with_label("Collapse all files")
            .with_disabled(!has_open),
        )
        .child(
            small_button(
                ctx,
                "diff-expand-all",
                "Expand all",
                ButtonVariant::Ghost,
                Some(IconKind::ChevronsUpDown),
                set_all(true).into(),
            )
            .with_label("Expand all files")
            .with_disabled(all_open),
        )
        .child(
            small_button(
                ctx,
                "diff-wrap",
                "Wrap lines",
                if wrap {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                },
                Some(IconKind::WrapText),
                DiffAction::SetWrap(!wrap).into(),
            )
            .with_checked(Some(wrap))
            .with_tooltip("Wrap long lines instead of scrolling horizontally"),
        );
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(12.0, 20.0, 10.0, 20.0)),
        )
        .child(bar)
}

fn progress(ctx: &RenderCtx<'_>, done: usize, total: usize) -> Element {
    const WIDTH: f32 = 96.0;
    let tokens = ctx.tokens;
    let target = WIDTH * done as f32 / total.max(1) as f32;
    let filled = ctx.ui.motion.value("diff:review-progress", target);
    Element::row(Role::Region)
        .with_test_id("diff-progress")
        .with_label("Files reviewed")
        .with_value(format!("{done} of {total} files reviewed"))
        .with_style(LayoutStyle::row().w(WIDTH).h(4.0).shrink(0.0).clip())
        .with_background(tokens.bg_surface_active)
        .with_radius(2.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(filled).h(4.0).shrink(0.0))
                .with_background(tokens.success)
                .with_motion("diff:review-progress", target, target, 160, Ease::Out),
        )
}

fn jump_menu(ctx: &RenderCtx<'_>, task: &OrchTask, doc: &DiffDoc) -> Option<Element> {
    if !ctx.ui.popovers.is_open(JUMP) {
        return None;
    }
    let items = ctx
        .state
        .diff_visible(&task.id, doc)
        .into_iter()
        .map(|index| {
            let file = &doc.files[index];
            let path = doc.path(index);
            let mark = if ctx.state.features.diff.is_reviewed(&task.id, path) {
                "✓ "
            } else {
                ""
            };
            MenuItem::new(
                format!("diff-jump-{index}"),
                format!(
                    "{mark}{} (+{} −{})",
                    file.display_path, file.additions, file.deletions
                ),
                DiffAction::Show {
                    task_id: task.id.clone(),
                    path: path.to_string(),
                }
                .into(),
            )
        })
        .collect();
    menu(ctx.ui, JUMP, Placement::default(), items, ctx.tokens)
}

fn round_last_row(mut inner: Element, is_last: bool) -> Element {
    if !is_last {
        return inner;
    }
    inner.radii = CornerRadii {
        tl: inner.radii.tl,
        tr: inner.radii.tr,
        br: 8.0,
        bl: 8.0,
    };
    if let Some(first) = inner.children.first_mut() {
        first.radii = CornerRadii {
            tl: first.radii.tl,
            tr: first.radii.tr,
            br: first.radii.br,
            bl: 8.0,
        };
    }
    inner
}

fn row(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    doc: &DiffDoc,
    items: &[DiffItem],
    index: usize,
    show_review_toggle: bool,
) -> Element {
    let wrap = ctx.state.features.diff.wrap;
    let is_last = matches!(
        items.get(index + 1),
        None | Some(DiffItem::Gap) | Some(DiffItem::File(_))
    );
    let element = match items[index] {
        DiffItem::File(file) => file_header(ctx, task, doc, file, show_review_toggle),
        DiffItem::Notice(file) => round_last_row(notice(ctx, &doc.files[file]), is_last),
        DiffItem::Line { file, hunk, line } => {
            let file = &doc.files[file];
            let key = format!("diff-line-{index}");
            round_last_row(
                line_row(ctx, key, file, &file.hunks[hunk], line, wrap),
                is_last,
            )
        }
        DiffItem::Gap => Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(10.0).shrink(0.0)),
    };
    if wrap {
        return element;
    }
    let mut element = element;
    element.style.min_width = Dim::Px(doc.widest as f32 * CHARACTER + GUTTERS);
    element
}

fn push_diff_spans(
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
                span.color = diff_token_color(token.kind, tokens);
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

pub(crate) fn line_row(
    ctx: &RenderCtx<'_>,
    key: String,
    file: &ParsedDiffFile,
    hunk: &DiffHunk,
    line: Option<usize>,
    wrap: bool,
) -> Element {
    let tokens = ctx.tokens;
    let theme = tokens.theme;
    let ln_border = pick(
        theme,
        Color::rgba(1.0, 1.0, 1.0, 0.05),
        Color::rgba(0.0, 0.0, 0.0, 0.06),
    );
    let Some(line) = line.and_then(|idx| hunk.lines.get(idx)) else {
        let row_bg = pick(theme, hex_a(0x388bfd, 0.11), hex(0xddf4ff));
        let gutter_bg = pick(theme, hex_a(0x388bfd, 0.18), hex(0xb6e3ff));
        let fg = pick(theme, hex(0x79b8ff), hex(0x0969da));
        let range_text = format!(
            "@@ -{},{} +{},{} @@",
            hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
        );
        let style = TextStyle {
            font: FontKind::Mono,
            size: 11.0,
            weight: FontWeight::Regular,
            line_height: 1.55,
            color: fg,
            align: TextAlign::Left,
            wrap,
        };
        let mut spans = vec![TextSpan::new(range_text, &style)];
        if !hunk.section_heading.is_empty() {
            let mut ctx_span = TextSpan::new(format!(" {}", hunk.section_heading), &style);
            ctx_span.color = fg.with_alpha(0.78);
            spans.push(ctx_span);
        }
        let gutter = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(76.0)
                    .shrink(0.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_background(gutter_bg)
            .child(
                Element::text(
                    "···",
                    TextStyle {
                        align: TextAlign::Center,
                        wrap: false,
                        ..style.clone()
                    },
                )
                .with_letter_spacing(1.0),
            );
        let sign_gap = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(18.0).shrink(0.0));
        let code_el = Element::rich_text(RichText::new(&style, spans))
            .with_selectable(Selectable {
                key: format!("{key}/0"),
                brk: BlockBreak::Line,
                ..Selectable::default()
            })
            .with_style(
                LayoutStyle::default()
                    .grow(1.0)
                    .shrink(if wrap { 1.0 } else { 0.0 })
                    .min_w(0.0)
                    .padding(Edges::new(2.0, 12.0, 2.0, 4.0)),
            );
        return Element::row(Role::Region)
            .with_test_id(key)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_h(21.0)
                    .min_w(0.0)
                    .shrink(0.0)
                    .align(Align::Stretch),
            )
            .with_background(row_bg)
            .child(gutter)
            .child(sign_gap)
            .child(code_el);
    };

    let (row_bg, gutter_bg, ln_color, sign_color, word_bg, sign) = match line.kind {
        DiffLineKind::Add => (
            pick(theme, hex_a(0x2ea043, 0.16), hex(0xe6ffec)),
            pick(theme, hex_a(0x2ea043, 0.22), hex(0xccffd8)),
            pick(theme, hex(0x68c97a), hex(0x1a7f37)),
            pick(theme, hex(0x3fb950), hex(0x1a7f37)),
            pick(theme, hex_a(0x3fb950, 0.36), hex(0xabf2bc)),
            "+",
        ),
        DiffLineKind::Del => (
            pick(theme, hex_a(0xf85149, 0.16), hex(0xffebe9)),
            pick(theme, hex_a(0xf85149, 0.22), hex(0xffd7d5)),
            pick(theme, hex(0xe67c76), hex(0xcf222e)),
            pick(theme, hex(0xf85149), hex(0xcf222e)),
            pick(theme, hex_a(0xf85149, 0.38), hex_a(0xff8182, 0.4)),
            "−",
        ),
        DiffLineKind::Context | DiffLineKind::Meta => (
            pick(theme, hex(0x141519), Color::WHITE),
            pick(theme, hex(0x141519), Color::WHITE),
            pick(theme, hex(0x828b99), hex(0x656d76)),
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            "",
        ),
    };
    let meta = line.kind == DiffLineKind::Meta;
    let code_color = if meta {
        tokens.text_muted
    } else {
        pick(theme, hex(0xd4d8e0), hex(0x1f2328))
    };
    let style = TextStyle {
        font: FontKind::Mono,
        size: if meta { 11.0 } else { 11.5 },
        weight: FontWeight::Regular,
        line_height: code::DIFF_ROW_HEIGHT / 11.5,
        color: code_color,
        align: TextAlign::Left,
        wrap,
    };
    let number = |n: Option<u32>, divider: bool| {
        let mut cell = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(38.0)
                    .padding(Edges::new(0.0, if divider { 6.0 } else { 7.0 }, 0.0, 7.0))
                    .shrink(0.0)
                    .align(Align::Stretch),
            )
            .with_background(gutter_bg)
            .child(
                Element::text(
                    n.map(|v| v.to_string()).unwrap_or_default(),
                    TextStyle {
                        color: ln_color,
                        align: TextAlign::Right,
                        wrap: false,
                        ..style.clone()
                    },
                )
                .with_style(LayoutStyle::default().grow(1.0)),
            );
        if divider {
            cell = cell.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                    .with_background(ln_border),
            );
        }
        cell
    };
    let language = Language::from_path(&file.new_path).filter(|_| !meta);
    let hl = language.map_or_else(Vec::new, |l| highlight_line(&line.text, l));
    let mark = SpanChip {
        fill: word_bg,
        border: None,
        radius: 2.0,
        pad_x: 0.0,
    };
    let mut spans = Vec::new();
    push_diff_spans(&line.text, &hl, &line.changed, Some(mark), &style, tokens, &mut spans);
    if spans.is_empty() {
        spans.push(TextSpan::new(" ", &style));
    }
    let code_el = Element::rich_text(RichText::new(&style, spans))
        .with_selectable(Selectable {
            key: format!("{key}/0"),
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
    let sign_el = Element::text(
        sign,
        TextStyle {
            color: sign_color,
            weight: FontWeight::SemiBold,
            align: TextAlign::Center,
            wrap: false,
            ..style.clone()
        },
    )
    .with_style(
        LayoutStyle::default()
            .w(18.0)
            .padding(Edges::new(0.0, 4.0, 0.0, 6.0))
            .shrink(0.0),
    );
    Element::row(Role::Region)
        .with_test_id(key)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .align(Align::Stretch),
        )
        .with_background(row_bg)
        .child(number(line.old_line, true))
        .child(number(line.new_line, false))
        .child(sign_el)
        .child(code_el)
}

fn notice(ctx: &RenderCtx<'_>, file: &ParsedDiffFile) -> Element {
    let tokens = ctx.tokens;
    let text = if file.truncated && !file.hunks.is_empty() {
        "Diff truncated at the 200 KB limit — later lines of this file are not shown."
    } else {
        file.notice.unwrap_or("No text changes in this file.")
    };
    Element::row(Role::Region)
        .with_label(text)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).p(10.0))
        .with_background(tokens.bg_surface)
        .child(wrapped(text, tokens.size_sm, tokens.text_muted))
}

fn status(file: &ParsedDiffFile) -> Option<(&'static str, Tone)> {
    if matches!(file.status.as_str(), "??" | "?") {
        Some(("Untracked", Tone::Success))
    } else if file.is_new || file.status == "A" {
        Some(("Added", Tone::Success))
    } else if file.is_deleted || file.status == "D" {
        Some(("Deleted", Tone::Danger))
    } else if file.is_renamed || file.status == "R" {
        Some(("Renamed", Tone::Warning))
    } else {
        None
    }
}

fn file_header(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    doc: &DiffDoc,
    index: usize,
    show_review_toggle: bool,
) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let file = &doc.files[index];
    let path = doc.path(index).to_string();
    let expanded = state.diff_expanded(&task.id, doc, index);
    let reviewed = state.features.diff.is_reviewed(&task.id, &path);
    let focused = state
        .features
        .diff
        .focused
        .as_ref()
        .is_some_and(|(t, p)| *t == task.id && *p == path);
    let (dir, name) = split_path(&path);
    let verb = if expanded { "Collapse" } else { "Expand" };
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };

    let header_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgb(26.0 / 255.0, 28.0 / 255.0, 34.0 / 255.0),
        ThemeMode::Light => Color::rgb(246.0 / 255.0, 248.0 / 255.0, 250.0 / 255.0),
    };
    let diff_border = diff_border_color(tokens.theme);
    let name_style = TextStyle {
        font: FontKind::Mono,
        size: 11.5,
        weight: if reviewed {
            FontWeight::Medium
        } else {
            FontWeight::SemiBold
        },
        line_height: 1.3,
        color: if reviewed {
            tokens.text_secondary
        } else {
            tokens.text_strong
        },
        align: TextAlign::Left,
        wrap: false,
    };

    let mut path_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .shrink(1.0)
                .min_w(0.0)
                .clip(),
        )
        .child(Element::text(name, name_style).ellipsis());
    if !dir.is_empty() {
        let mut dir_el = Element::text(
            dir.trim_end_matches('/'),
            TextStyle {
                font: FontKind::Mono,
                size: 10.5,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_secondary,
                align: TextAlign::Left,
                wrap: false,
            },
        )
        .ellipsis();
        dir_el.style.flex_shrink = 10.0;
        path_row = path_row.child(dir_el);
    }

    let mut title = Element::row(Role::Button)
        .with_test_id(format!("diff-file-{index}"))
        .with_label(format!("{verb} diff for {}", file.display_path))
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .padding(Edges::xy(2.0, 1.0))
                .gap(5.0)
                .align(Align::Center)
                .clip(),
        )
        .with_action(
            DiffAction::SetExpanded {
                task_id: task.id.clone(),
                path: path.clone(),
                expanded: !expanded,
            }
            .into(),
        )
        .with_focusable(true)
        .with_selected(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(chevron, tokens.text_secondary, 13.0))
        .child(Element::icon(IconKind::FileCode2, tokens.text_secondary, 13.0))
        .child(path_row);
    if let Some((text, tone)) = status(file) {
        let (pill_bg, _, pill_fg) = tone.colors(tokens);
        title = title.child(
            Element::row(Role::Badge)
                .with_label(text)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(5.0, 1.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(pill_bg)
                .with_radius(999.0)
                .child(
                    label(text, tokens.size_2xs, FontWeight::SemiBold, pill_fg)
                        .with_letter_spacing_em(0.01),
                ),
        );
    }
    if let Some(meta) = doc.meta(index).filter(|m| m.tier != ReviewTier::MustReview) {
        let hint = if meta.reason.is_empty() {
            tier_label(meta.tier).to_string()
        } else {
            format!("{} · {}", tier_label(meta.tier), meta.reason)
        };
        title = title.child(text_line(hint, 10.5, tokens.text_muted).ellipsis());
    }

    let del_color = pick(tokens.theme, hex(0xf85149), hex(0xcf222e));
    let mut blocks = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(1.5)
            .margin(Edges::new(0.0, 0.0, 0.0, 2.0))
            .shrink(0.0)
            .align(Align::Center),
    );
    let neutral_block = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.14),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.12),
    };
    for block in diff_stat_blocks(file.additions, file.deletions, 5) {
        let color: Color = match block {
            DiffStatBlock::Add => tokens.success,
            DiffStatBlock::Del => del_color,
            DiffStatBlock::Neutral => neutral_block,
        };
        blocks = blocks.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(color)
                .with_radius(1.5),
        );
    }

    let mut diffstat = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(4.0).shrink(0.0).align(Align::Center));
    if file.additions > 0 {
        diffstat = diffstat.child(Element::text(
            format!("+{}", file.additions),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.success,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if file.deletions > 0 {
        diffstat = diffstat.child(Element::text(
            format!("−{}", file.deletions),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: del_color,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if file.additions > 0 || file.deletions > 0 {
        diffstat = diffstat.child(blocks);
    }

    let copy_id = format!("diff-copy-{index}");
    let copied = state.features.diff.just_copied(&path, state.now_ms);
    let copy_hovered = ctx.is_hovered(&copy_id);
    let copy_focused = ctx.is_focused(&copy_id);
    let copy_btn = Element::row(Role::Button)
        .with_test_id(&copy_id)
        .with_label(format!("Copy path {path}"))
        .with_tooltip("Copy file path")
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if copy_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(5.0)
        .with_action(DiffAction::CopyPath(path.clone()).into())
        .with_focusable(true)
        .with_focused(copy_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            if copied {
                IconKind::Check
            } else {
                IconKind::Copy
            },
            if copy_hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            12.0,
        ));

    let mut meta_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).shrink(0.0).align(Align::Center));
    if file.additions > 0 || file.deletions > 0 {
        meta_row = meta_row.child(diffstat);
    }
    if show_review_toggle {
        meta_row = meta_row.child(
            small_button(
                ctx,
                &format!("diff-reviewed-{index}"),
                "Reviewed",
                ButtonVariant::Secondary,
                reviewed.then_some(IconKind::Check),
                DiffAction::SetReviewed {
                    task_id: task.id.clone(),
                    path: path.clone(),
                    reviewed: !reviewed,
                }
                .into(),
            )
            .with_label(format!("Mark {path} as reviewed"))
            .with_checked(Some(reviewed)),
        );
    }
    meta_row = meta_row.child(copy_btn);

    let row_id = format!("diff-file-row-{index}");
    let title_id = format!("diff-file-{index}");
    let reviewed_id = format!("diff-reviewed-{index}");
    let card_active = ctx.is_hovered(&row_id)
        || ctx.is_hovered(&title_id)
        || ctx.is_hovered(&copy_id)
        || ctx.is_hovered(&reviewed_id)
        || ctx.is_focused(&title_id)
        || ctx.is_focused(&copy_id)
        || ctx.is_focused(&reviewed_id);
    let tier = doc.meta(index).map(|m| m.tier);
    let target_opacity = match tier {
        Some(ReviewTier::LowPriority) if !expanded && !card_active => 0.66,
        Some(ReviewTier::Skim) if !card_active => 0.86,
        _ => 1.0,
    };
    let op_key = format!("diff-card-op:{index}");
    let opacity = ctx.ui.motion.value(&op_key, target_opacity);

    let radii = CornerRadii {
        tl: 8.0,
        tr: 8.0,
        br: if expanded { 0.0 } else { 8.0 },
        bl: if expanded { 0.0 } else { 8.0 },
    };
    let row_id = format!("diff-file-row-{index}");
    let row_hovered = ctx.is_hovered(&row_id) || ctx.is_hovered(&format!("diff-file-{index}"));
    let mut header = Element::row(Role::ListItem)
        .with_test_id(row_id)
        .with_label(file.display_path.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(34.0)
                .shrink(0.0)
                .padding(Edges::xy(8.0, 6.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(header_bg)
        .with_radii(radii)
        .with_motion(op_key, target_opacity, target_opacity, 140, Ease::Out)
        .with_effects(opacity, 0.0, 0.0)
        .child(title)
        .child(meta_row);
    if focused {
        header = header.with_border(Border::new(1.0, tokens.focus_ring));
    }
    if !row_hovered && !focused {
        if let Some(meta) = doc.meta(index) {
            if meta.tier == ReviewTier::LowPriority && !expanded {
                header = header.with_effects(0.66, 0.0, 0.0);
            } else if meta.tier == ReviewTier::Skim {
                header = header.with_effects(0.86, 0.0, 0.0);
            }
        }
    }
    if !expanded {
        return header;
    }
    let sep = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(diff_border);
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(header)
        .child(sep)
}
