use crate::features::widgets::{
    banner, empty_state, icon_button, loading, small_button, text_line, wrapped,
};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, DiffAction, Ease, Edges, FontKind, FontWeight, GuideAction, IconKind,
    RichText, Role, TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::{badge, code, label, mono_line, virtual_list, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    ChangeGuideResponse, HunkVerdict, OrchTask, RankingState, ReviewCommand, ReviewHunk,
    ReviewLevel,
};
use roger_state::features::guide::{GuideDoc, GuideItem, GuideList, GUIDE_LIST};
use roger_state::logic::review::change_guide::{format_count, review_level_label, split_path};

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let command = || ReviewCommand::Guide {
        task_id: task.id.clone(),
    };
    let retry = || {
        small_button(
            ctx,
            "guide-retry",
            "Retry",
            ButtonVariant::Secondary,
            None,
            GuideAction::Load(task.id.clone()).into(),
        )
    };
    let unavailable = "No review guide available for this task.";
    let Some(guide) = state.features.guide.guides.get(&task.id) else {
        return match state.load_error(command()) {
            Some(error) => empty_state(
                ctx,
                "guide-error",
                "Couldn't load the review guide",
                error,
                vec![retry()],
            ),
            None if state.connection.is_live() => {
                loading(ctx, "guide-loading", "Loading review guide")
            }
            None => empty_state(ctx, "guide-unavailable", unavailable, "", Vec::new()),
        };
    };
    if !guide.available {
        let message = guide.error.as_deref().filter(|e| !e.is_empty());
        return empty_state(
            ctx,
            "guide-unavailable",
            message.unwrap_or(unavailable),
            "",
            vec![retry()],
        );
    }
    if guide.review.state == RankingState::NotGenerated {
        return not_generated(ctx, task, guide);
    }
    let Some(doc) = state.guide_doc(&task.id) else {
        return empty_state(ctx, "guide-unavailable", unavailable, "", Vec::new());
    };
    let items = state.guide_items(&task.id, &doc);
    let count = items.len();
    let mut list = virtual_list(
        ctx.ui,
        GUIDE_LIST,
        count,
        code::DIFF_ROW_HEIGHT,
        ctx.tokens,
        |index| {
            let top = if index == 0 { 18.0 } else { 0.0 };
            let bottom = if index + 1 == count { 36.0 } else { 0.0 };
            let mut inner = Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
                .child(row(ctx, task, guide, &doc, items[index], index));
            inner.style.max_width = Dim::Px(1064.0);
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .justify(Justify::Center)
                        .padding(Edges::new(top, 28.0, bottom, 28.0)),
                )
                .child(inner)
        },
    );
    list.style.flex_grow = 1.0;
    let list = list.selection_region(GUIDE_LIST);

    let mut body = Element::column(Role::Region)
        .with_test_id("inspector-guide")
        .with_label("Review guide")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .clip(),
        );
    if let Some(error) = state.load_error(command()) {
        body = body.child(banner(
            ctx,
            "guide-stale",
            Tone::Warning,
            "Stale — couldn't refresh",
            error,
            vec![retry()],
        ));
    }
    body.child(list)
}

fn generating(ctx: &RenderCtx<'_>, task_id: &str) -> bool {
    ctx.state.is_loading(ReviewCommand::GenerateGuide {
        task_id: task_id.to_string(),
    })
}

fn not_generated(ctx: &RenderCtx<'_>, task: &OrchTask, guide: &ChangeGuideResponse) -> Element {
    let files = guide.changed_files.len();
    if files == 0 {
        return empty_state(ctx, "guide-empty", "Nothing to review", "", Vec::new());
    }
    let busy = generating(ctx, &task.id);
    let noun = if files == 1 { "file" } else { "files" };
    let generate = small_button(
        ctx,
        "guide-generate",
        if busy {
            "Generating…"
        } else {
            "Generate review guide"
        },
        ButtonVariant::Primary,
        None,
        GuideAction::Generate(task.id.clone()).into(),
    )
    .with_disabled(busy || ctx.state.read_only);
    empty_state(
        ctx,
        "guide-not-generated",
        "No review guide yet",
        &format!("{} {noun} changed.", format_count(files)),
        vec![generate],
    )
}

fn stacked(children: Vec<Element>) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .gap(6.0)
                .padding(Edges::xy(0.0, 8.0)),
        )
        .children(children)
}

fn inline(children: Vec<Element>) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .gap(8.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0),
        )
        .children(children)
}

fn row(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    guide: &ChangeGuideResponse,
    doc: &GuideDoc,
    item: GuideItem,
    index: usize,
) -> Element {
    let tokens = ctx.tokens;
    let review = &guide.review;
    match item {
        GuideItem::Head => head(ctx, task, guide, doc),
        GuideItem::NothingToReview => {
            let why = if guide.scope == "branch" {
                format!(
                    "No changes between {} and {}.",
                    guide.branch.as_deref().unwrap_or("this branch"),
                    guide.base_ref.as_deref().unwrap_or("its base")
                )
            } else {
                "The working tree is clean.".to_string()
            };
            stacked(vec![
                inline(vec![
                    Element::icon(IconKind::CheckCircle2, tokens.text_muted, 14.0),
                    label(
                        "Nothing to review",
                        tokens.size_md,
                        FontWeight::SemiBold,
                        tokens.text_strong,
                    ),
                ]),
                wrapped(why, tokens.size_sm, tokens.text_muted),
            ])
            .with_test_id("guide-nothing")
        }
        GuideItem::NoneStandOut => {
            let among = if doc.layout.unranked.is_empty() {
                ""
            } else {
                " among the ranked changes"
            };
            Element::row(Role::Region)
                .with_test_id("guide-none-stand-out")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .gap(6.0)
                        .padding(Edges::xy(0.0, 6.0))
                        .align(Align::Center),
                )
                .child(Element::icon(IconKind::CheckCircle2, tokens.text_muted, 13.0))
                .child(wrapped(
                    format!("Nothing stands out as needing review{among}."),
                    11.5,
                    tokens.text_muted,
                ))
        }
        GuideItem::Story(story) => story_head(ctx, guide, doc, story),
        GuideItem::AllReviewed => stacked(vec![inline(vec![
            Element::icon(IconKind::CheckCircle2, tokens.success, 14.0),
            text_line("All reviewed", tokens.size_sm, tokens.success),
        ])]),
        GuideItem::Path(hunk) => {
            let (dir, name) = split_path(&review.hunks[hunk].path);
            inline(vec![
                label(name, tokens.size_sm, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
                mono_line(dir, tokens.size_xs, tokens.text_muted).ellipsis(),
            ])
            .with_label(review.hunks[hunk].path.clone())
        }
        GuideItem::Card { hunk, show_path } => card(ctx, task, &review.hunks[hunk], hunk, show_path),
        GuideItem::Why(hunk) => why(ctx, &review.hunks[hunk]),
        GuideItem::Line {
            hunk,
            section,
            line,
        } => match doc.parsed[hunk].as_ref() {
            Some(file) => crate::features::diff::line_row(
                ctx,
                format!("guide-line-{index}"),
                file,
                &file.hunks[section],
                line,
                true,
            ),
            None => Element::row(Role::Region),
        },
        GuideItem::NoPatch(_) => stacked(vec![wrapped(
            "Nothing to show here — open the file in Diff.",
            tokens.size_sm,
            tokens.text_muted,
        )]),
        GuideItem::ListHead(list) => list_head(ctx, task, guide, doc, list),
        GuideItem::Keys => stacked(vec![text_line(
            "j k move · v reviewed · ↵ expand",
            tokens.size_xs,
            tokens.text_muted,
        )])
        .with_test_id("guide-keys"),
        GuideItem::Gap => Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(12.0).shrink(0.0)),
    }
}

fn head(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    guide: &ChangeGuideResponse,
    doc: &GuideDoc,
) -> Element {
    let tokens = ctx.tokens;
    let review = &guide.review;
    let title = if guide.title.is_empty() {
        "Changes"
    } else {
        &guide.title
    };
    let branch = guide.branch.as_deref();
    let scope = match guide.base_ref.as_deref() {
        Some(base) if guide.scope == "branch" => {
            format!("{} ← {base}", branch.unwrap_or("HEAD"))
        }
        _ => format!("{} · uncommitted", branch.unwrap_or("working tree")),
    };
    let ranked = review.state == RankingState::Ranked;
    let mut rows = vec![
        Element::text(
            title,
            TextStyle {
                font: FontKind::Sans,
                size: 18.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: true,
            },
        )
        .with_letter_spacing_em(-0.012)
        .with_role(Role::Heading)
        .with_test_id("guide-title"),
        inline(vec![
            mono_line(scope, tokens.size_xs, tokens.text_secondary).ellipsis(),
            Element::row(Role::Badge)
                .with_test_id("guide-ranking")
                .with_label(if ranked { "AI ranked" } else { "Rules only" })
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 1.0))
                        .shrink(0.0)
                        .min_w(0.0)
                        .max_w_full()
                        .align(Align::Center),
                )
                .with_background(if ranked {
                    tokens.accent_soft
                } else {
                    tokens.bg_surface
                })
                .with_radius(999.0)
                .child(
                    label(
                        if ranked { "AI ranked" } else { "Rules only" },
                        10.5,
                        FontWeight::Medium,
                        if ranked {
                            tokens.accent_text
                        } else {
                            tokens.text_secondary
                        },
                    )
                    .ellipsis(),
                ),
            text_line(
                if review.guide_found {
                    "Using this repo's review guide"
                } else {
                    "No review guide in this repo"
                },
                11.5,
                tokens.text_muted,
            )
            .ellipsis(),
        ]),
    ];
    if guide.source == "ai" && !guide.summary.is_empty() {
        rows.push(wrapped(&*guide.summary, tokens.size_base, tokens.text_secondary));
    }
    let to_review = doc.layout.to_review.len();
    if doc.layout.total > 0 {
        let needs = if doc.layout.total == 1 {
            "change needs"
        } else {
            "changes need"
        };
        let n = format_count(to_review);
        let total = format_count(doc.layout.total);
        let base = TextStyle {
            font: FontKind::Sans,
            size: tokens.size_base,
            weight: FontWeight::Regular,
            line_height: 1.4,
            color: tokens.text_primary,
            align: TextAlign::Left,
            wrap: true,
        };
        let mut lead = TextSpan::new(n.clone(), &base);
        lead.size = 17.0;
        lead.weight = FontWeight::SemiBold;
        lead.color = tokens.text_strong;
        let mut mid = TextSpan::new(format!(" of {total}"), &base);
        mid.color = tokens.text_muted;
        let tail = TextSpan::new(format!(" {needs} review"), &base);
        rows.push(
            Element::rich_text(RichText::new(&base, vec![lead, mid, tail]))
                .with_test_id("guide-count")
                .with_label(format!("{n} of {total} {needs} review")),
        );
    }
    if to_review > 0 {
        let done = ctx.state.guide_reviewed_count(&task.id, doc);
        let progress = format!("{done} of {to_review} reviewed");
        let pct = (done as f32 / to_review as f32 * 100.0).clamp(0.0, 100.0);
        let anim_pct = ctx.ui.motion.value("guide:review-progress", pct);
        rows.push(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .gap(10.0)
                        .align(Align::Center),
                )
                .child(
                    Element::row(Role::Region)
                        .with_label("Review progress")
                        .with_value(progress.clone())
                        .with_style(LayoutStyle::row().grow(1.0).h(2.0).min_w(0.0).clip())
                        .with_background(tokens.border_medium)
                        .with_radius(2.0)
                        .child(
                            Element::container(Role::Region)
                                .with_style({
                                    let mut s = LayoutStyle::default().h(2.0).shrink(0.0);
                                    s.width = Dim::Percent(anim_pct);
                                    s
                                })
                                .with_background(tokens.accent_color)
                                .with_motion("guide:review-progress", pct, pct, 220, Ease::Out),
                        ),
                )
                .child(
                    text_line(progress, 11.0, tokens.text_muted).with_test_id("guide-progress"),
                ),
        );
    }
    let text_btn = |id: &str, text: &str| {
        let hovered = ctx.is_hovered(id);
        let focused = ctx.is_focused(id);
        let mut style = TextStyle {
            font: FontKind::Sans,
            size: 11.5,
            weight: FontWeight::Medium,
            line_height: 1.4,
            color: tokens.accent_text,
            align: TextAlign::Left,
            wrap: false,
        };
        if ctx.state.read_only {
            style.color = tokens.text_muted;
        }
        let mut span = TextSpan::new(text, &style);
        span.underline = hovered && !ctx.state.read_only;
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text)
            .with_style(LayoutStyle::row().shrink(0.0).align(Align::Center))
            .with_action(GuideAction::Generate(task.id.clone()).into())
            .with_disabled(ctx.state.read_only)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(if ctx.state.read_only {
                CursorKind::Default
            } else {
                CursorKind::Pointer
            })
            .child(Element::rich_text(RichText::new(&style, vec![span])))
    };
    if generating(ctx, &task.id) || review.state == RankingState::Pending {
        rows.push(
            Element::row(Role::Region)
                .with_test_id("guide-pending")
                .with_label("AI is still ranking")
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .child(Element::icon(IconKind::Refresh, tokens.text_muted, 12.0))
                .child(wrapped(
                    "AI is still ranking. Changes caught by the built-in rules are already shown.",
                    11.5,
                    tokens.text_muted,
                )),
        );
    } else if review.state == RankingState::RulesOnly {
        rows.push(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .wrapping()
                        .min_w(0.0),
                )
                .child(
                    text_line(
                        "AI has not ranked these changes.",
                        11.5,
                        tokens.text_muted,
                    )
                    .ellipsis(),
                )
                .child(text_btn("guide-rank", "Rank with AI")),
        );
    } else if review.state == RankingState::Failed {
        let message = match review.error.as_deref() {
            Some(error) if !error.is_empty() => format!("AI ranking failed: {error}"),
            _ => "AI ranking failed".to_string(),
        };
        rows.push(
            Element::row(Role::Region)
                .with_test_id("guide-failed")
                .with_label(message.clone())
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .wrapping()
                        .min_w(0.0),
                )
                .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 12.0))
                .child(
                    wrapped(message, 11.5, tokens.text_primary)
                        .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                )
                .child(text_btn("guide-rank-retry", "Retry")),
        );
    }
    for warning in &review.guide_warnings {
        rows.push(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 12.0))
                .child(wrapped(
                    format!("Review guide: {warning}"),
                    tokens.size_sm,
                    tokens.warning,
                )),
        );
    }
    stacked(rows)
}

fn level_tone(level: ReviewLevel) -> Tone {
    match level {
        ReviewLevel::Critical => Tone::Danger,
        ReviewLevel::High => Tone::Warning,
        ReviewLevel::Medium | ReviewLevel::Low | ReviewLevel::Unknown => Tone::Neutral,
    }
}

fn story_head(
    ctx: &RenderCtx<'_>,
    guide: &ChangeGuideResponse,
    doc: &GuideDoc,
    story: usize,
) -> Element {
    let tokens = ctx.tokens;
    let data = &guide.review.stories[story];
    let view = &doc.layout.stories[story];
    let mut rows = vec![inline(vec![
        label(
            &*data.title,
            tokens.size_md,
            FontWeight::SemiBold,
            tokens.text_strong,
        )
        .with_role(Role::Heading)
        .ellipsis(),
        badge(review_level_label(data.level), level_tone(data.level), tokens),
        text_line(
            format!("{} of {}", view.review_count, view.total),
            tokens.size_xs,
            tokens.text_muted,
        )
        .with_style(LayoutStyle::default().shrink(0.0)),
    ])];
    if !data.summary.is_empty() {
        rows.push(wrapped(&*data.summary, tokens.size_sm, tokens.text_secondary));
    }
    stacked(rows).with_test_id(format!("guide-story-{story}"))
}

fn card(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    hunk: &ReviewHunk,
    index: usize,
    show_path: bool,
) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let guide = &state.features.guide;
    let reviewed = !show_path && guide.is_reviewed(&task.id, hunk);
    let open = guide.is_open(&task.id, &hunk.key, !show_path && !reviewed);
    let focused = guide
        .focused
        .as_ref()
        .is_some_and(|(t, k)| *t == task.id && *k == hunk.key);
    let line = if hunk.new_start > 0 {
        hunk.new_start
    } else {
        hunk.old_start
    };
    let location = if line > 0 {
        format!("Line {line}")
    } else {
        "Whole file".to_string()
    };
    let (tag, tone) = match hunk.verdict {
        HunkVerdict::Review => (review_level_label(hunk.level), level_tone(hunk.level)),
        HunkVerdict::Mechanical => ("Mechanical", Tone::Muted),
        HunkVerdict::Unranked => ("Not ranked", Tone::Muted),
        HunkVerdict::Skim | HunkVerdict::Unknown => ("Skim", Tone::Muted),
    };
    let chevron = if open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let suffix = if reviewed { ", reviewed" } else { "" };
    let mut toggle = Element::row(Role::Button)
        .with_test_id(format!("guide-card-{index}"))
        .with_label(format!("{}, {location}{suffix}", hunk.path))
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
            GuideAction::SetOpen {
                task_id: task.id.clone(),
                key: hunk.key.clone(),
                open: !open,
            }
            .into(),
        )
        .with_focusable(true)
        .with_selected(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(chevron, tokens.text_muted, 12.0))
        .child(badge(tag, tone, tokens));
    if show_path {
        let (dir, name) = split_path(&hunk.path);
        toggle = toggle
            .child(
                label(
                    name,
                    tokens.size_sm,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .ellipsis(),
            )
            .child(mono_line(dir, tokens.size_xs, tokens.text_muted).ellipsis());
    }
    toggle = toggle.child(
        text_line(&*location, tokens.size_sm, tokens.text_secondary)
            .with_style(LayoutStyle::default().shrink(0.0)),
    );

    let border = if focused {
        Border::new(1.0, tokens.focus_ring)
    } else {
        Border::new(1.0, tokens.border_subtle)
    };
    let mut head = Element::row(Role::ListItem)
        .with_label(format!("{}, {location}{suffix}", hunk.path))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .h(34.0)
                .shrink(0.0)
                .px(10.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(border)
        .with_radius(tokens.radius_md)
        .child(toggle)
        .child(
            mono_line(
                format!("+{}", format_count(hunk.additions)),
                tokens.size_xs,
                tokens.success,
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(
            mono_line(
                format!("−{}", format_count(hunk.deletions)),
                tokens.size_xs,
                tokens.danger,
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    if !show_path {
        head = head.child(
            small_button(
                ctx,
                &format!("guide-reviewed-{index}"),
                "Reviewed",
                ButtonVariant::Secondary,
                reviewed.then_some(IconKind::Check),
                GuideAction::ToggleReviewed {
                    task_id: task.id.clone(),
                    key: hunk.key.clone(),
                }
                .into(),
            )
            .with_label(format!("Mark {} {location} as reviewed", hunk.path))
            .with_checked(Some(reviewed))
            .with_tooltip(if reviewed {
                "Reviewed"
            } else {
                "Mark as reviewed (v)"
            }),
        );
    }
    let open_in_diff: UiAction = DiffAction::Show {
        task_id: task.id.clone(),
        path: hunk.path.clone(),
    }
    .into();
    head.child(
        icon_button(
            ctx,
            &format!("guide-open-{index}"),
            &format!("Open {} in Diff", hunk.path),
            IconKind::ArrowUpRight,
            open_in_diff,
        )
        .with_tooltip("Open in Diff"),
    )
}

fn why(ctx: &RenderCtx<'_>, hunk: &ReviewHunk) -> Element {
    let tokens = ctx.tokens;
    let mut rows = Vec::new();
    if let Some(reason) = &hunk.reason {
        rows.push(wrapped(&**reason, tokens.size_sm, tokens.text_strong));
    }
    if let Some(off_task) = &hunk.off_task {
        rows.push(wrapped(
            format!("Not part of the task: {off_task}"),
            tokens.size_sm,
            tokens.warning,
        ));
    }
    if let Some(rule) = &hunk.rule {
        rows.push(wrapped(
            format!("Always shown: {rule}"),
            tokens.size_sm,
            tokens.text_muted,
        ));
    }
    stacked(rows)
}

fn list_head(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    guide: &ChangeGuideResponse,
    doc: &GuideDoc,
    list: GuideList,
) -> Element {
    let key = list.key(&guide.review);
    let open = ctx.state.features.guide.is_open(&task.id, &key, false);
    let (id, text) = match list {
        GuideList::Rest(story) => {
            let count = doc.layout.stories[story].rest.len();
            let noun = if count == 1 { "change" } else { "changes" };
            (
                format!("guide-rest-{story}"),
                format!("{} related low-risk {noun}", format_count(count)),
            )
        }
        GuideList::Unranked => (
            "guide-unranked".to_string(),
            format!(
                "Not ranked yet · {}",
                format_count(doc.layout.unranked.len())
            ),
        ),
        GuideList::More => {
            let count = doc.layout.more.len();
            let noun = if count == 1 { "change" } else { "changes" };
            (
                "guide-more".to_string(),
                format!("{} more {noun} you can skip", format_count(count)),
            )
        }
    };
    let icon = if open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    inline(vec![small_button(
        ctx,
        &id,
        &text,
        ButtonVariant::Ghost,
        Some(icon),
        GuideAction::SetOpen {
            task_id: task.id.clone(),
            key,
            open: !open,
        }
        .into(),
    )
    .with_checked(Some(open))])
}
