use crate::features::widgets::{
    empty_state, icon_button, loading, small_button, text_line, wrapped,
};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, DiffAction, Edges, FontWeight, IconKind, Role, ScrollAxis, UiAction,
    UiCommand,
};
use roger_kit::{badge, code, label, menu, mono_line, virtual_list, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Dim, Element, LayoutStyle, Placement};
use roger_protocol::{OrchTask, ReviewCommand, ReviewTier};
use roger_state::features::diff::{DiffDoc, DiffItem, DIFF_LIST};
use roger_state::logic::review::change_guide::{split_path, tier_label, DiffTierFilter};
use roger_state::logic::review::diff::{
    diff_stat_blocks, DiffHunk, DiffLineKind, DiffStatBlock, ParsedDiffFile,
};
use roger_text::diff::{DiffLine, DiffLineKind as RowKind, DiffRow};
use roger_text::highlight::{highlight_line, Language};

const JUMP: &str = "diff-jump";
const CHARACTER: f32 = 7.0;
const GUTTERS: f32 = 120.0;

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
                .gap(5.0)
                .align(Align::Center)
                .shrink(1.0)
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
    vec![yielding(meta)]
}

pub fn header_actions(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let mut items = header_meta(ctx, task);
    items.push(icon_button(
        ctx,
        "inspector-diff-refresh",
        "Refresh",
        IconKind::Refresh,
        DiffAction::Refresh(task.id.clone()).into(),
    ));
    items
}

fn yielding(mut stat: Element) -> Element {
    stat.style.flex_shrink = 1.0;
    stat.style.min_width = Dim::Px(0.0);
    stat.style.overflow_clip = true;
    stat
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

    let items = state.diff_items(&task.id, &doc);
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
        .children(filter_bar(ctx, task, diff.files.len()))
        .child(toolbar(ctx, task, &doc, diff.truncated, &items));
    if items.is_empty() {
        let message = if state.diff_scope(&task.id, &doc).is_empty() {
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
        |index| row(ctx, task, &doc, items[index], index),
    );
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::xy(12.0, 0.0);
    if !wrap {
        list = roger_kit::scroll_axis(list, ScrollAxis::Both);
    }
    body = body.child(
        list.with_label("Changed files")
            .selection_region(DIFF_LIST),
    );
    body.children(jump_menu(ctx, task, &doc))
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
                    .shrink(0.0)
                    .px(12.0)
                    .py(6.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(tokens.accent_soft)
            .child(text_line(said, tokens.size_xs, tokens.text_secondary))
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

fn toolbar(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    doc: &DiffDoc,
    truncated: bool,
    items: &[DiffItem],
) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let scope = state.diff_scope(&task.id, doc);
    let total = scope.len();
    let reviewed = scope
        .iter()
        .filter(|&&i| state.features.diff.is_reviewed(&task.id, doc.path(i)))
        .count();
    let shown = items
        .iter()
        .filter(|item| matches!(item, DiffItem::File(_)))
        .count();

    let mut bar = Element::row(Role::Region)
        .with_test_id("diff-toolbar")
        .with_label("Diff review")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(38.0)
                .shrink(0.0)
                .px(12.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_chat);

    if !doc.guide.is_empty() {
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
        bar = bar.child(group);
        if shown < total {
            bar = bar.child(text_line(
                format!("{} hidden", total - shown),
                tokens.size_xs,
                tokens.text_muted,
            ));
        }
    }

    let count = format!("{reviewed} / {total} reviewed");
    bar = bar
        .child(
            text_line(count, tokens.size_xs, tokens.text_secondary)
                .with_test_id("diff-reviewed-count"),
        )
        .child(progress(ctx, reviewed, total));
    if truncated {
        bar = bar.child(
            badge("Truncated at 200 KB", Tone::Warning, tokens)
                .with_tooltip("The diff exceeded the 200 KB display limit"),
        );
    }
    bar = bar.child(roger_kit::spacer());

    let open = items
        .iter()
        .filter(|item| matches!(item, DiffItem::Line { line: None, .. } | DiffItem::Notice(_)))
        .count();
    let set_all = |expanded| DiffAction::SetAllExpanded {
        task_id: task.id.clone(),
        expanded,
    };
    let all_open = state.diff_all_expanded(&task.id, doc, &scope);
    let wrap = state.features.diff.wrap;
    bar.child(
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
            None,
            set_all(false).into(),
        )
        .with_label("Collapse all files")
        .with_disabled(open == 0),
    )
    .child(
        small_button(
            ctx,
            "diff-expand-all",
            "Expand all",
            ButtonVariant::Ghost,
            None,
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
            None,
            DiffAction::SetWrap(!wrap).into(),
        )
        .with_checked(Some(wrap)),
    )
}

fn progress(ctx: &RenderCtx<'_>, done: usize, total: usize) -> Element {
    const WIDTH: f32 = 96.0;
    let tokens = ctx.tokens;
    let filled = WIDTH * done as f32 / total.max(1) as f32;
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
                .with_background(tokens.success),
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

fn row(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    doc: &DiffDoc,
    item: DiffItem,
    index: usize,
) -> Element {
    let wrap = ctx.state.features.diff.wrap;
    let element = match item {
        DiffItem::File(file) => file_header(ctx, task, doc, file),
        DiffItem::Notice(file) => notice(ctx, &doc.files[file]),
        DiffItem::Line { file, hunk, line } => {
            let file = &doc.files[file];
            let key = format!("diff-line-{index}");
            line_row(ctx, key, file, &file.hunks[hunk], line, wrap)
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

pub(crate) fn line_row(
    ctx: &RenderCtx<'_>,
    key: String,
    file: &ParsedDiffFile,
    hunk: &DiffHunk,
    line: Option<usize>,
    wrap: bool,
) -> Element {
    let row = match line.and_then(|line| hunk.lines.get(line)) {
        None => {
            let section = &hunk.section_heading;
            let text = format!(
                "@@ -{},{} +{},{} @@ {section}",
                hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
            );
            DiffRow {
                line: DiffLine {
                    kind: RowKind::Hunk,
                    text: text.trim_end().to_string(),
                    old_line: None,
                    new_line: None,
                },
                words: Vec::new(),
                tokens: Vec::new(),
            }
        }
        Some(line) => {
            let (kind, sign) = match line.kind {
                DiffLineKind::Add => (RowKind::Added, "+"),
                DiffLineKind::Del => (RowKind::Removed, "-"),
                DiffLineKind::Context | DiffLineKind::Meta => (RowKind::Context, " "),
            };
            let meta = line.kind == DiffLineKind::Meta;
            let language = Language::from_path(&file.new_path).filter(|_| !meta);
            DiffRow {
                line: DiffLine {
                    kind,
                    text: format!("{}{}", if meta { "" } else { sign }, line.text),
                    old_line: line.old_line,
                    new_line: line.new_line,
                },
                words: line.changed.clone(),
                tokens: language.map_or_else(Vec::new, |l| highlight_line(&line.text, l)),
            }
        }
    };
    let mut rows = code::diff_rows(&key, std::slice::from_ref(&row), 0..1, wrap, ctx.tokens);
    rows.pop().map_or_else(
        || Element::row(Role::Region),
        |element| element.with_test_id(key),
    )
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

fn file_header(ctx: &RenderCtx<'_>, task: &OrchTask, doc: &DiffDoc, index: usize) -> Element {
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

    let mut title = Element::row(Role::Button)
        .with_test_id(format!("diff-file-{index}"))
        .with_label(format!("{verb} diff for {}", file.display_path))
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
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
        .with_cursor(roger_core::CursorKind::Pointer)
        .child(Element::icon(chevron, tokens.text_muted, 12.0))
        .child(label(
            name,
            tokens.size_sm,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));
    if !dir.is_empty() {
        title = title.child(mono_line(
            dir.trim_end_matches('/'),
            tokens.size_xs,
            tokens.text_muted,
        ));
    }
    if let Some((text, tone)) = status(file) {
        title = title.child(badge(text, tone, tokens));
    }
    if let Some(meta) = doc.meta(index).filter(|m| m.tier != ReviewTier::MustReview) {
        let hint = if meta.reason.is_empty() {
            tier_label(meta.tier).to_string()
        } else {
            format!("{} · {}", tier_label(meta.tier), meta.reason)
        };
        title = title.child(text_line(hint, tokens.size_xs, tokens.text_muted));
    }

    let mut blocks = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(1.0).shrink(0.0).align(Align::Center));
    for block in diff_stat_blocks(file.additions, file.deletions, 5) {
        let color: Color = match block {
            DiffStatBlock::Add => tokens.success,
            DiffStatBlock::Del => tokens.danger,
            DiffStatBlock::Neutral => tokens.border_medium,
        };
        blocks = blocks.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(color),
        );
    }

    let copied = state.features.diff.just_copied(&path, state.now_ms);
    let border = if focused {
        Border::new(1.0, tokens.focus_ring)
    } else {
        Border::new(1.0, tokens.border_subtle)
    };
    Element::row(Role::ListItem)
        .with_test_id(format!("diff-file-row-{index}"))
        .with_label(file.display_path.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(36.0)
                .shrink(0.0)
                .px(10.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(border)
        .with_radius(tokens.radius_md)
        .child(title)
        .child(mono_line(
            format!("+{}", file.additions),
            tokens.size_xs,
            tokens.success,
        ))
        .child(mono_line(
            format!("−{}", file.deletions),
            tokens.size_xs,
            tokens.danger,
        ))
        .child(blocks)
        .child(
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
        )
        .child(icon_button(
            ctx,
            &format!("diff-copy-{index}"),
            &format!("Copy path {path}"),
            if copied {
                IconKind::Check
            } else {
                IconKind::Share
            },
            DiffAction::CopyPath(path.clone()).into(),
        ))
}
