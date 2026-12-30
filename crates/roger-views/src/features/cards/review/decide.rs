use super::super::{hold_buttons, tool_buttons, tool_note};
use super::{disabled, line, Card, PAD_X};
use roger_core::{
    Border, Color, Edges, FontKind, FontWeight, IconKind, InspectorTab, MergeChoice, ReviewAction,
    Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::{
    button_with_kbd, divider, label, paragraph, split_wrapping_row, wrapping_row, ButtonVariant,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{MergeCheck, OrchTaskStatus};
use roger_state::features::cards::tool_fix::ToolStage;
use roger_state::features::review::{ReviewBusy, CLOSE_CANCEL_ID, MERGE_ANYWAY_CANCEL_ID};
use roger_state::logic::review::followup::no_diff_followup_button;
use roger_state::logic::threads::merge_recovery::{describe_merge_blocker, MergeBlockerTone};

const FILES_SHOWN: usize = 5;
const FAILED_TESTS_SHOWN: usize = 6;
const OUTPUT_LINES_SHOWN: usize = 8;

struct Act<'a> {
    id: &'a str,
    text: &'a str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    kbd: Option<&'a str>,
    tooltip: Option<String>,
    action: UiAction,
}

impl<'a> Act<'a> {
    fn new(id: &'a str, text: &'a str, action: impl Into<UiAction>) -> Self {
        Self {
            id,
            text,
            variant: ButtonVariant::Ghost,
            icon: None,
            kbd: None,
            tooltip: None,
            action: action.into(),
        }
    }

    fn primary(mut self) -> Self {
        self.variant = ButtonVariant::Primary;
        self
    }

    fn secondary(mut self) -> Self {
        self.variant = ButtonVariant::Secondary;
        self
    }

    fn icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    fn kbd(mut self, kbd: &'a str) -> Self {
        self.kbd = Some(kbd);
        self
    }

    fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }
}

impl Card<'_, '_> {
    fn act(&self, act: Act<'_>) -> Element {
        let ctx = self.ctx;
        let button = button_with_kbd(
            act.id,
            act.text,
            act.variant,
            act.icon,
            None,
            act.kbd,
            act.action,
            ctx.is_hovered(act.id),
            ctx.is_focused(act.id),
            ctx.tokens,
        );
        let button = match act.tooltip {
            Some(tooltip) => button.with_tooltip(tooltip),
            None => button,
        };
        disabled(button, self.busy)
    }

    fn doing(&self, busy: ReviewBusy) -> bool {
        self.ctx.state.review_busy(&self.task.id) == Some(busy)
    }

    fn merging(&self, choice: MergeChoice) -> bool {
        self.doing(ReviewBusy::Merge(choice))
    }

    fn merge(&self, choice: MergeChoice) -> ReviewAction {
        ReviewAction::Merge {
            task_id: self.id(),
            choice,
        }
    }

    fn retry_push<'a>(&self, id: &'a str) -> Act<'a> {
        let base = &self.facts.base_branch;
        let text = if self.merging(MergeChoice::RetryPush) {
            "Retrying push…"
        } else {
            "Retry push"
        };
        Act::new(id, text, self.merge(MergeChoice::RetryPush))
            .primary()
            .icon(IconKind::Upload)
            .tooltip(format!("Retry pushing {base} to origin/{base}"))
    }

    fn dismiss_push<'a>(&self, id: &'a str) -> Act<'a> {
        let text = if self.doing(ReviewBusy::DismissPushFailure) {
            "Dismissing…"
        } else {
            "Dismiss"
        };
        Act::new(id, text, ReviewAction::DismissPushFailure(self.id()))
            .tooltip("Close this card and push manually later")
    }
}

fn tone(card: &Card, danger: bool) -> Color {
    if danger {
        card.ctx.tokens.danger
    } else {
        card.ctx.tokens.warning
    }
}

fn bar(card: &Card, danger: bool, test_id: &str) -> Element {
    let tone = tone(card, danger);
    let dark = card.ctx.tokens.theme == roger_core::ThemeMode::Dark;
    let border_alpha = if danger {
        if dark { 0.38 } else { 0.30 }
    } else if dark {
        0.36
    } else {
        0.30
    };
    let fill_alpha = if danger && !dark { 0.09 } else { 0.14 };
    Element::column(Role::Status)
        .with_test_id(test_id)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                .with_background(tone.with_alpha(border_alpha)),
        )
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(18.0, 12.0))
                        .gap(9.0)
                        .shrink(0.0),
                )
                .with_background(tone.with_alpha(fill_alpha)),
        )
}

fn bar_inner(mut wrapper: Element, children: Vec<Element>) -> Element {
    if let Some(body) = wrapper.children.get_mut(1) {
        body.children.extend(children);
    }
    wrapper
}

fn indented(child: Element) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(0.0, 0.0, 0.0, 22.0))
                .shrink(0.0),
        )
        .child(child)
}

fn heading(card: &Card, danger: bool, title: &str, detail: &str) -> Element {
    let tokens = card.ctx.tokens;
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Start)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(Element::icon(
                    IconKind::AlertTriangle,
                    tone(card, danger),
                    14.0,
                )),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
                .child(label(title, 12.0, FontWeight::SemiBold, tokens.text_strong))
                .child(paragraph(detail, 11.0, tokens.text_primary, 1.45)),
        )
}

pub(super) fn recovery(card: &Card) -> Vec<Element> {
    if card.facts.push_failed {
        return push_recovery(card);
    }
    blocker_recovery(card).into_iter().collect()
}

fn push_recovery(card: &Card) -> Vec<Element> {
    let tokens = card.ctx.tokens;
    let base = &card.facts.base_branch;
    let title = format!("Merged locally into {base} — push to origin failed");
    let error = card.task.merge_push_error.as_deref().unwrap_or_default();
    let hint = format!(
        "Your merged commits are already on local '{base}' and the worktree was cleaned up. A message starts a new worktree from '{base}'. Roger never force-pushes."
    );
    let actions = indented(
        line()
            .child(card.act(card.retry_push("review-bar-retry-push")))
            .child(card.act(card.dismiss_push("review-bar-dismiss-push"))),
    );
    let bar = bar_inner(
        bar(card, false, "review-push-recovery")
            .with_label(title.clone())
            .with_value(error),
        vec![
            heading(card, false, &title, error),
            actions,
            indented(paragraph(hint, 10.0, tokens.text_muted, 1.4)),
        ],
    );
    vec![
        bar,
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(0.0, PAD_X, 10.0, PAD_X))
                    .shrink(0.0),
            )
            .child(card.composer()),
    ]
}

fn blocker_recovery(card: &Card) -> Option<Element> {
    let tokens = card.ctx.tokens;
    let blocker = card.task.merge_blocker.as_ref()?;
    let view = describe_merge_blocker(blocker, &card.facts.base_branch);
    let danger = view.tone == MergeBlockerTone::Danger;
    let fixing = card.state.is_some_and(|c| c.fixing_manually);

    let mut top = heading(card, danger, &view.title, &view.detail);
    if view.can_dismiss {
        let dismiss = card.act(
            Act::new(
                "review-dismiss-blocker",
                "",
                ReviewAction::DismissBlocker(card.id()),
            )
            .icon(IconKind::X),
        );
        // why: a focus ring adds a border, and a wider button rewraps the detail under the click.
        let fixed = LayoutStyle::row()
            .w(36.0)
            .h(28.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .shrink(0.0);
        top = top.child(
            dismiss
                .with_style(fixed)
                .with_label("Dismiss merge recovery options"),
        );
    }
    let mut body_items = vec![top];

    if !view.files.is_empty() {
        let all = card.state.is_some_and(|c| c.show_all_files);
        let shown = if all { view.files.len() } else { FILES_SHOWN };
        let shown = shown.min(view.files.len());
        let status_color = tone(card, danger);
        let mut files = Vec::new();
        for file in &view.files[..shown] {
            let text = format!("{} {}", file.status, file.path);
            let chip = Element::row(Role::Region)
                .with_tooltip(text)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .gap(5.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .max_w_full()
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(6.0)
                .child(
                    Element::text(
                        file.status.clone(),
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.0,
                            weight: FontWeight::SemiBold,
                            line_height: 1.35,
                            color: status_color,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .with_style(LayoutStyle::default().shrink(0.0)),
                )
                .child(
                    Element::text(
                        file.path.clone(),
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.0,
                            weight: FontWeight::Regular,
                            line_height: 1.35,
                            color: tokens.text_primary,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .ellipsis(),
                );
            files.push(chip);
        }
        let extra = view.total_files.saturating_sub(shown);
        if extra > 0 {
            let more = format!("+{extra} more");
            files.push(if view.files.len() > shown {
                card.act(Act::new(
                    "review-more-files",
                    &more,
                    ReviewAction::ShowAllBlockerFiles(card.id()),
                ))
            } else {
                label(more, 10.0, FontWeight::Regular, tokens.text_muted)
            });
        }
        let mut rows = wrapping_row(6.0)
            .with_label("Affected files")
            .children(files);
        rows.style = rows.style.w_full().shrink(0.0);
        body_items.push(indented(rows));
    }

    if let Some(check) = blocker.checks.as_ref().filter(|_| view.can_fix_checks) {
        body_items.extend(failed_checks(card, check).map(indented));
    }

    let worktree = card.task.worktree_path.as_deref().filter(|p| !p.is_empty());
    if let Some(path) = worktree.filter(|_| fixing) {
        let base = blocker.base_branch.as_deref().filter(|base| !base.is_empty());
        let base = base.unwrap_or(&card.facts.base_branch);
        let cmd = format!("git rebase {base}");
        let mut steps_row = wrapping_row(6.0)
            .child(label("Run", 11.5, FontWeight::Regular, tokens.text_secondary))
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(5.0, 1.0))
                            .min_w(0.0)
                            .max_w_full()
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(4.0)
                    .child(
                        Element::text(
                            cmd,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 10.5,
                                weight: FontWeight::Regular,
                                line_height: 1.35,
                                color: tokens.text_primary,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .ellipsis(),
                    ),
            )
            .child(
                paragraph(
                    "in this worktree, fix the conflicts and commit.",
                    11.5,
                    tokens.text_secondary,
                    1.35,
                )
                .with_style(LayoutStyle::default().min_w(0.0).max_w_full()),
            );
        steps_row.style = steps_row.style.w_full().shrink(0.0);
        body_items.push(indented(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
                .child(steps_row)
                .child(
                    Element::text(
                        path,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.5,
                            weight: FontWeight::Regular,
                            line_height: 1.35,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                    )
                    .with_test_id("review-worktree-path"),
                ),
        ));
    }

    let offer = card.ctx.state.merge_tool_offer(card.task);
    if let Some(offer) = &offer {
        body_items.extend(tool_note(card.ctx, "review", offer).map(indented));
    }

    if view.can_merge_anyway && card.state.is_some_and(|c| c.confirming_merge_anyway) {
        body_items.push(indented(merge_anyway_confirm(card)));
        return Some(blocker_bar(card, danger, &view.title, &view.detail, body_items));
    }

    let mut actions = Vec::new();
    let id = card.id();
    if view.can_fix_checks {
        let choice = MergeChoice::FixChecks;
        let text = if card.merging(choice) {
            "Sending to agent…"
        } else {
            "Fix & merge"
        };
        let fix = Act::new("review-fix-checks", text, card.merge(choice));
        actions.push(card.act(fix.primary().icon(IconKind::Sparkle).kbd("⌘1")));
    }
    if view.can_resolve_conflicts && fixing {
        let text = if card.doing(ReviewBusy::CheckAgain) {
            "Checking…"
        } else {
            "Check again"
        };
        let check = Act::new(
            "review-check-again",
            text,
            ReviewAction::CheckAgain(id.clone()),
        );
        let copy = Act::new(
            "review-copy-path",
            "Copy path",
            ReviewAction::CopyWorktreePath(id.clone()),
        );
        let back = ReviewAction::FixManually {
            task_id: id.clone(),
            manual: false,
        };
        actions.push(card.act(check.primary().icon(IconKind::RotateCw).kbd("⌘1")));
        if worktree.is_some() {
            actions.push(card.act(copy.secondary().icon(IconKind::Copy)));
        }
        actions.push(card.act(Act::new("review-fix-back", "Back", back)));
    } else if view.can_resolve_conflicts {
        let text = |choice, idle: &'static str| {
            if card.merging(choice) {
                "Sending to agent…"
            } else {
                idle
            }
        };
        let resolve = MergeChoice::ResolveAndMerge;
        let review = MergeChoice::ResolveThenReview;
        let merge = Act::new(
            "review-resolve-merge",
            text(resolve, "Resolve & merge"),
            card.merge(resolve),
        );
        let then_review = Act::new(
            "review-resolve-review",
            text(review, "Resolve, then review"),
            card.merge(review),
        );
        let manual = ReviewAction::FixManually {
            task_id: id.clone(),
            manual: true,
        };
        let manual = Act::new("review-fix-manually", "I’ll fix it myself", manual);
        actions.push(card.act(merge.primary().icon(IconKind::Sparkle).kbd("⌘1")));
        actions.push(card.act(then_review.secondary()));
        actions.push(card.act(manual));
    }
    if view.can_stash_and_merge {
        let choice = MergeChoice::StashAndMerge;
        let text = if card.merging(choice) {
            "Stashing & merging…"
        } else {
            "Stash & Merge"
        };
        let stash = Act::new("review-stash-merge", text, card.merge(choice));
        actions.push(card.act(stash.primary().icon(IconKind::Archive).tooltip(
            "Temporarily stash uncommitted changes (including untracked files), merge this branch, then pop the stash back",
        )));
    }
    if view.can_commit_wip_and_merge {
        let choice = MergeChoice::CommitWipAndMerge;
        let text = if card.merging(choice) {
            "Committing WIP & merging…"
        } else {
            "Commit WIP & Merge"
        };
        let commit = Act::new("review-commit-wip", text, card.merge(choice));
        actions.push(card.act(commit.secondary().icon(IconKind::GitCommitHorizontal).tooltip(
            "Commit your local uncommitted changes on the primary checkout as a WIP commit, then merge this branch",
        )));
    }
    if view.can_approve_missing_worktree {
        let dismiss = Act::new(
            "review-dismiss-missing",
            "Dismiss from deck",
            ReviewAction::DismissMissingWorktree(id.clone()),
        );
        actions.push(card.act(dismiss.secondary().icon(IconKind::Check)));
    }
    let installing = offer.as_ref().is_some_and(|offer| {
        matches!(offer.stage, ToolStage::Starting | ToolStage::Running { .. })
    });
    let install = offer
        .as_ref()
        .map(|offer| tool_buttons(card.ctx, "review", offer, Some("⌘1")))
        .unwrap_or_default();
    let has_install = !install.is_empty();
    actions.extend(install.into_iter().map(|button| disabled(button, card.busy)));
    if view.can_retry && !installing {
        let (text, tooltip) = if view.can_merge_anyway {
            ("Run again", "Run the tests again and merge if they pass")
        } else {
            (
                "Retry",
                "Re-check primary checkout and try merging again",
            )
        };
        let retry = Act::new(
            "review-retry-merge",
            text,
            card.merge(MergeChoice::Default),
        )
        .icon(IconKind::RotateCw)
        .tooltip(tooltip);
        let retry = match (view.can_merge_anyway, view.can_fix_checks) {
            (true, false) if has_install => retry.secondary(),
            (true, false) => retry.primary().kbd("⌘1"),
            (true, true) => retry.secondary(),
            _ => retry,
        };
        actions.push(card.act(retry));
    }
    if view.can_merge_anyway {
        let ask = ReviewAction::AskMergeAnyway(id.clone());
        actions.push(card.act(Act::new("review-merge-anyway", "Merge anyway", ask)));
    }
    if view.can_dismiss {
        let cancel = ReviewAction::DismissBlocker(id);
        actions.push(card.act(Act::new("review-cancel-blocker", "Cancel", cancel)));
    }
    let mut action_row = wrapping_row(8.0).children(actions);
    action_row.style = action_row.style.w_full().shrink(0.0);
    body_items.push(indented(action_row));
    if let Some(hint) = view.hint.filter(|_| !fixing) {
        body_items.push(indented(paragraph(hint, 10.0, tokens.text_muted, 1.4)));
    }
    Some(blocker_bar(card, danger, &view.title, &view.detail, body_items))
}

fn blocker_bar(
    card: &Card,
    danger: bool,
    title: &str,
    detail: &str,
    items: Vec<Element>,
) -> Element {
    bar_inner(
        bar(card, danger, "review-blocker")
            .with_label(title)
            .with_value(detail),
        items,
    )
}

fn failed_checks(card: &Card, check: &MergeCheck) -> Option<Element> {
    let tokens = card.ctx.tokens;
    let mono = |text: &str, color| {
        Element::text(
            text,
            TextStyle {
                font: FontKind::Mono,
                size: 10.5,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color,
                align: TextAlign::Left,
                wrap: true,
            },
        )
    };
    let list = Element::column(Role::Region)
        .with_test_id("review-failed-tests")
        .with_style(LayoutStyle::column().w_full().gap(3.0).shrink(0.0));
    if check.failed_tests.is_empty() {
        let lines: Vec<&str> = check.output_tail.trim_end().lines().collect();
        let tail = lines[lines.len().saturating_sub(OUTPUT_LINES_SHOWN)..].join("\n");
        return (!tail.is_empty()).then(|| {
            list.with_label("Test output")
                .child(mono(&tail, tokens.text_primary))
        });
    }
    let shown = check.failed_tests.len().min(FAILED_TESTS_SHOWN);
    let more = check.failed_total.max(check.failed_tests.len()) - shown;
    Some(
        list.with_label("Failing tests")
            .children(
                check.failed_tests[..shown]
                    .iter()
                    .map(|name| mono(name, tokens.text_primary)),
            )
            .children(
                (more > 0).then(|| mono(&format!("+{more} more"), tokens.text_muted)),
            ),
    )
}

fn merge_anyway_confirm(card: &Card) -> Element {
    let tokens = card.ctx.tokens;
    let base = &card.facts.base_branch;
    let message = format!("Merge into {base} without passing tests?");
    let description =
        "The tests did not pass for this commit. The thread will record that you merged it anyway.";
    let cancel = ReviewAction::CancelMergeAnyway(card.id());
    let text = if card.merging(MergeChoice::MergeAnyway) {
        "Merging…"
    } else {
        "Merge anyway"
    };
    let merge = Act::new(
        "review-merge-anyway-confirm",
        text,
        card.merge(MergeChoice::MergeAnyway),
    );
    Element::column(Role::Dialog)
        .with_test_id("review-merge-anyway-dialog")
        .with_label(message.clone())
        .with_value(description)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(label(
            message,
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(paragraph(description, 11.0, tokens.text_secondary, 1.4))
        .child(
            line()
                .child(card.act(Act::new(MERGE_ANYWAY_CANCEL_ID, "Cancel", cancel.clone()).secondary()))
                .child(card.act(merge.primary())),
        )
        .on_escape(cancel.into())
}

pub(super) fn close_confirm(card: &Card) -> Option<Element> {
    if !card.state.is_some_and(|c| c.confirming_close) {
        return None;
    }
    let tokens = card.ctx.tokens;
    let message = "Close without merging?";
    let description = format!(
        "Nothing is merged into {}. Keep the branch to come back to it later, or delete everything to remove the thread, its artifacts, worktree and branch for good.",
        card.facts.base_branch
    );
    let delete = if card.doing(ReviewBusy::Delete) {
        "Deleting…"
    } else {
        "Delete everything"
    };
    let keep = if card.doing(ReviewBusy::CloseUnmerged) {
        "Closing…"
    } else {
        "Close, keep branch"
    };
    let cancel = Act::new(
        CLOSE_CANCEL_ID,
        "Cancel",
        ReviewAction::CancelClose(card.id()),
    );
    let delete = Act::new(
        "review-close-delete",
        delete,
        ReviewAction::Delete(card.id()),
    );
    let keep = Act::new(
        "review-close-keep",
        keep,
        ReviewAction::CloseUnmerged(card.id()),
    );
    let mut buttons = wrapping_row(8.0)
        .child(card.act(cancel.secondary()))
        .child(card.act(delete.secondary()))
        .child(card.act(keep.primary()));
    buttons.style = buttons.style.w_full().justify(Justify::End).shrink(0.0);
    Some(
        Element::column(Role::Dialog)
            .with_test_id("review-close-confirm")
            .with_label(message)
            .with_value(description.clone())
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(PAD_X, 12.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border))
            .child(label(
                message,
                12.5,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(paragraph(description, 12.0, tokens.text_secondary, 1.4))
            .child(buttons)
            .on_escape(ReviewAction::CancelClose(card.id()).into()),
    )
}

pub(super) fn footer(card: &Card) -> Element {
    let mut buttons = split_wrapping_row(8.0)
        .child(leading(card))
        .child(
            hold_buttons(card.ctx, card.deck, ReviewAction::Submit(card.id()).into())
                .map_or_else(|| trailing(card), |buttons| wrapping_row(8.0).children(buttons)),
        );
    buttons.style = buttons
        .style
        .padding(Edges::xy(PAD_X, 11.0))
        .shrink(0.0);
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(divider(card.ctx.tokens))
        .child(buttons)
}

fn leading(card: &Card) -> Element {
    let facts = &card.facts;
    let id = card.id();
    let mut left = wrapping_row(8.0);
    if facts.push_failed {
        left = left.child(card.act(card.dismiss_push("deck-dismiss")));
    } else if facts.read_only {
        let text = if card.doing(ReviewBusy::Done) {
            "Closing…"
        } else {
            "Done"
        };
        let done = Act::new("deck-dismiss", text, ReviewAction::Done(id))
            .kbd("⌘2")
            .tooltip("Start nothing — close this card and keep the thread in History");
        left = left.child(card.act(done));
    } else if facts.can_close_unmerged() {
        let close = Act::new("deck-dismiss", "Close", ReviewAction::AskClose(id))
            .kbd("⌘2")
            .tooltip("Close without merging, then keep or delete the branch");
        left = left.child(card.act(close));
    }
    let open = |tab| card.open(&card.task.id, tab);
    let activity = Act::new("review-activity", "Activity", open(InspectorTab::Activity))
        .icon(IconKind::Activity);
    left = left.child(card.act(activity));
    let artifacts = card.artifact_count();
    if artifacts > 0 {
        let all_text = format!("All artifacts ({artifacts})");
        let all = Act::new(
            "review-all-artifacts",
            &all_text,
            open(InspectorTab::Artifacts),
        )
        .icon(IconKind::Layers)
        .tooltip("Inspect every artifact produced by this thread");
        left = left.child(card.act(all));
    }
    left
}

fn trailing(card: &Card) -> Element {
    let right = wrapping_row(8.0);
    let facts = &card.facts;
    let id = card.id();
    if facts.push_failed {
        return right.child(card.act(card.retry_push("review-retry-push").kbd("⌘1")));
    }
    if facts.read_only {
        return read_only_actions(card, right);
    }
    if card.has_conflicts() {
        return right;
    }
    if facts.no_diff {
        let has_input = card.ctx.state.review_has_input(&id);
        let followup = no_diff_followup_button(has_input, card.doing(ReviewBusy::Followup));
        let action = if has_input {
            ReviewAction::SendFollowup(id.clone())
        } else {
            ReviewAction::FocusFollowup(id.clone())
        };
        let text = if card.doing(ReviewBusy::Accept) {
            "Accepting…"
        } else {
            "Accept"
        };
        let tooltip = if facts.worktree {
            "Accept outcome, move thread to History, and clean up the unused empty worktree"
        } else {
            "Accept outcome and move thread to History"
        };
        let followup = Act::new("review-followup", followup.label, action)
            .secondary()
            .icon(IconKind::MessageSquare)
            .tooltip(followup.tooltip);
        let accept = Act::new("review-accept", text, ReviewAction::Accept(id))
            .primary()
            .icon(IconKind::Check)
            .kbd("⌘1")
            .tooltip(tooltip);
        return right.child(card.act(followup)).child(card.act(accept));
    }
    if card.has_conflicts() || card.held_by_tests() {
        return right;
    }
    merge_actions(card, right)
}

fn read_only_actions(card: &Card, right: Element) -> Element {
    let id = card.id();
    let has_input = card.ctx.state.review_has_input(&id);
    let sending = if card.doing(ReviewBusy::Followup) {
        "Sending…"
    } else {
        "Ask follow-up"
    };
    let tooltip = if has_input {
        "Send your question or tweaks to continue this audit thread"
    } else {
        "Type a question or attach context above to ask a follow-up in this thread"
    };
    let followup = ReviewAction::SendFollowup(id.clone());
    let followup = Act::new("audit-followup", sending, followup)
        .secondary()
        .icon(IconKind::MessageSquare)
        .tooltip(tooltip);
    let followup = card.act(followup);
    let primary = card.read_only_primary();
    let start = ReviewAction::StartThreads(id);
    let start = Act::new("audit-start-thread", &primary.label, start)
        .primary()
        .icon(IconKind::ArrowRight)
        .kbd("⌘1")
        .tooltip(primary.tooltip.clone());
    let start = card.act(start);
    right
        .child(disabled(followup, !has_input && !card.busy))
        .child(disabled(start, !primary.enabled && !card.busy))
}

fn merge_actions(card: &Card, mut right: Element) -> Element {
    let facts = &card.facts;
    let base = &facts.base_branch;
    let id = card.id();
    let checking = card.state.is_some_and(|c| c.approve_after_check);
    if card.task.status == OrchTaskStatus::Testing && facts.mergeable {
        let ship = card.merge(MergeChoice::ShipNow);
        let ship = Act::new("review-ship-now", "Ship now", ship)
            .secondary()
            .tooltip(format!("Stop the final checks and merge into {base} now"));
        right = right.child(disabled(card.act(ship), checking && !card.busy));
    }
    let primary = if facts.mergeable {
        let text = if card.merging(MergeChoice::Default) || checking {
            "Merging…".to_string()
        } else if base.chars().count() <= 16 {
            format!("Merge to {base}")
        } else {
            "Merge & Done".to_string()
        };
        let merge_id = format!("task-merge-{id}");
        let branch = card.task.branch.as_deref().unwrap_or_default();
        let tooltip = if facts.worktree {
            format!("Merge {branch} into {base} and clean up worktree")
        } else {
            format!("Merge {branch} into {base}")
        };
        let merge = Act::new(&merge_id, &text, UiAction::MergeTask(id))
            .primary()
            .icon(IconKind::GitMerge)
            .kbd("⌘1")
            .tooltip(tooltip);
        card.act(merge)
    } else {
        let text = if card.doing(ReviewBusy::Approve) {
            "Approving…"
        } else {
            "Approve & Done"
        };
        let approve = Act::new("review-approve", text, ReviewAction::Approve(id))
            .primary()
            .icon(IconKind::Check)
            .kbd("⌘1")
            .tooltip("Approve and dismiss from deck");
        card.act(approve)
    };
    right.child(disabled(primary, checking && !card.busy))
}
