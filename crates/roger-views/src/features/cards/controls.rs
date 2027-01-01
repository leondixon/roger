use super::shell::CardButton;
use crate::features::inspector::followup::xs_button;
use crate::features::widgets::{banner, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorAction, InspectorTab, Role,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::{label, mono_line, split_wrapping_row, wrapping_row, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::{
    LoopMode, LoopPhase, LoopStopReason, MergeCheckState, OrchTask, OrchTaskStatus,
};
use roger_state::logic::threads::restart_resume::is_resumed_after_restart;
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::threads_hud::{can_cancel_merge, describe_task_loop_badge};

pub(super) fn thread_controls(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    shows: impl Fn(Notice) -> bool,
) -> Vec<Element> {
    let merge = merge_notice(task)
        .filter(|notice| shows(*notice))
        .and_then(|notice| merge_banner(ctx, task, notice));
    loop_banner(ctx, task).into_iter().chain(merge).collect()
}

pub(super) fn open_work_button(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let (id, text, tab, icon) = if task.is_repoless() {
        (
            "card-open-artifacts",
            "Artifacts",
            InspectorTab::Artifacts,
            IconKind::FileText,
        )
    } else {
        (
            "card-open-diff",
            "Diff",
            InspectorTab::Diff,
            IconKind::GitCompare,
        )
    };
    let open = UiAction::OpenInspector {
        task_id: task.id.clone(),
        tab,
    };
    CardButton::new(id, text, open)
        .variant(ButtonVariant::Ghost)
        .icon(icon)
        .build(ctx)
}

pub(super) fn retry_push_button(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    small_button(
        ctx,
        "card-retry-push",
        "Retry push",
        ButtonVariant::Primary,
        Some(IconKind::Upload),
        InspectorAction::RetryPush(task.id.clone()).into(),
    )
}

fn flexible(mut element: Element) -> Element {
    element.style.flex_grow = 1.0;
    element.style.flex_shrink = 1.0;
    element.style.min_width = Dim::Px(0.0);
    element
}

fn stop_reason_text(reason: Option<LoopStopReason>) -> &'static str {
    match reason {
        Some(LoopStopReason::Passed) => "Loop passed",
        Some(LoopStopReason::MaxIterations) => "Loop stopped · Max iterations reached",
        Some(LoopStopReason::RepeatedFailure) => "Loop stopped · Repeated identical failure",
        Some(LoopStopReason::CheckTimeout) => "Loop stopped · Check timed out",
        Some(LoopStopReason::UserStopped) => "Loop stopped by user",
        Some(LoopStopReason::Cancelled) => "Loop cancelled",
        Some(LoopStopReason::TurnError) => "Loop stopped · Turn error",
        _ => "Loop stopped",
    }
}

fn check_duration(duration_ms: u64) -> String {
    if duration_ms < 1000 {
        format!("{duration_ms}ms")
    } else {
        format!("{:.1}s", duration_ms as f64 / 1000.0)
    }
}

fn loop_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let tokens = ctx.tokens;
    let config = task
        .loop_config
        .as_ref()
        .filter(|config| config.mode != LoopMode::Off)?;
    let state = task.loop_state.as_ref();
    let active = describe_task_loop_badge(task).is_some_and(|badge| badge.active);
    let iteration = state.map_or(0, |s| s.iteration);
    let after_pass = state.is_some_and(|s| s.stop_after_current);
    let max = config.max_iterations;
    let heading = if active {
        let suffix = if state.is_some_and(|s| s.phase == LoopPhase::Checking) {
            " · Checking…"
        } else if after_pass {
            " · Stopping after pass"
        } else {
            ""
        };
        format!(
            "Loop active · Iteration {} of {max}{suffix}",
            iteration.max(1)
        )
    } else {
        let reason = stop_reason_text(state.and_then(|s| s.stop_reason));
        if iteration > 0 {
            format!("{reason} ({iteration}/{max})")
        } else {
            reason.to_string()
        }
    };
    let (kind, detail) = if config.mode == LoopMode::ShellCheck {
        ("Shell check", config.verify_command.as_deref())
    } else {
        ("Self-check", config.check_criteria.as_deref())
    };
    let meta = match detail.filter(|d| !d.is_empty()) {
        Some(detail) => format!("{kind}: {detail}"),
        None => kind.to_string(),
    };
    let (bg, border, icon_color) = match state.and_then(|s| s.stop_reason) {
        _ if active => (tokens.accent_soft, tokens.accent_border, tokens.accent_text),
        Some(LoopStopReason::Passed) => (
            tokens.success.with_alpha(0.12),
            tokens.success.with_alpha(0.36),
            tokens.success,
        ),
        Some(LoopStopReason::UserStopped | LoopStopReason::Cancelled) | None => (
            tokens.bg_surface,
            tokens.border_subtle,
            tokens.text_secondary,
        ),
        Some(_) => (
            tokens.warning.with_alpha(0.12),
            tokens.warning.with_alpha(0.36),
            tokens.warning,
        ),
    };
    let mut meta_row = wrapping_row(5.0);
    meta_row.style = meta_row.style.w_full();
    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        meta_row = meta_row.child(text_line(
            format!("{kind}:"),
            tokens.size_xs,
            tokens.text_secondary,
        ));
        if config.mode == LoopMode::ShellCheck {
            meta_row = meta_row.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(5.0, 1.0))
                            .align(Align::Center)
                            .min_w(0.0)
                            .max_w_full()
                            .shrink(1.0),
                    )
                    .with_background(tokens.bg_elevated)
                    .with_radius(tokens.radius_sm)
                    .child(mono_line(detail, tokens.size_2xs, tokens.text_primary).ellipsis()),
            );
        } else {
            meta_row = meta_row.child(flexible(wrapped(
                detail,
                tokens.size_xs,
                tokens.text_secondary,
            )));
        }
    } else {
        meta_row = meta_row.child(text_line(kind, tokens.size_xs, tokens.text_secondary));
    }
    let mut actions = Vec::new();
    if active {
        let stop = |graceful| {
            InspectorAction::StopLoop {
                task_id: task.id.clone(),
                graceful,
            }
            .into()
        };
        actions.push(
            xs_button(
                ctx,
                "card-loop-stop-after",
                "Stop after pass",
                ButtonVariant::Secondary,
                None,
                stop(true),
            )
            .with_disabled(after_pass),
        );
        actions.push(xs_button(
            ctx,
            "card-loop-stop",
            "Stop loop",
            ButtonVariant::Danger,
            None,
            stop(false),
        ));
    }
    let mut head = split_wrapping_row(8.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Start),
                )
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                                .shrink(0.0),
                        )
                        .child(Element::icon(IconKind::Repeat, icon_color, 12.0)),
                )
                .child(
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .grow(1.0)
                                .shrink(1.0)
                                .min_w(0.0)
                                .gap(2.0),
                        )
                        .child(
                            label(
                                heading.clone(),
                                tokens.size_xs,
                                FontWeight::SemiBold,
                                tokens.text_strong,
                            )
                            .ellipsis(),
                        )
                        .child(meta_row),
                ),
        )
        .children((!actions.is_empty()).then(|| wrapping_row(6.0).children(actions)));
    head.style = head.style.align(Align::Start);
    let mut column = Element::column(Role::Region)
        .with_test_id("card-loop")
        .with_label(heading)
        .with_value(meta)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(12.0, 9.0)),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(head);
    let Some(check) = state.and_then(|s| s.last_check.as_ref()) else {
        return Some(column);
    };
    let outcome = if check.passed {
        "passed".to_string()
    } else if check.timed_out {
        "timed out".to_string()
    } else {
        match check.exit_code {
            Some(code) => format!("exit {code}"),
            None => "exit error".to_string(),
        }
    };
    let open = ctx.state.features.inspector.loop_output_open;
    let mut line = split_wrapping_row(8.0)
        .child(
            mono_line(
                format!(
                    "Last check (iter {}): {outcome} · {}",
                    check.iteration,
                    check_duration(check.duration_ms)
                ),
                tokens.size_2xs,
                tokens.text_secondary,
            )
            .ellipsis(),
        );
    line.style = line.style.padding(Edges::new(6.0, 0.0, 0.0, 0.0));
    if !check.output_tail.is_empty() {
        let tid = "card-loop-output-toggle";
        let hovered = ctx.is_hovered(tid);
        let focused = ctx.is_focused(tid);
        line = line.child(
            Element::row(Role::Button)
                .with_test_id(tid)
                .with_label(if open { "Hide output" } else { "Show output" })
                .with_checked(Some(open))
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_elevated
                })
                .with_border(Border::new(
                    1.0,
                    if focused {
                        tokens.focus_ring
                    } else if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(tokens.radius_sm)
                .with_action(InspectorAction::ToggleLoopOutput.into())
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .child(label(
                    if open { "Hide output" } else { "Show output" },
                    tokens.size_2xs,
                    FontWeight::Medium,
                    tokens.text_primary,
                )),
        );
    }
    column = column.child(roger_kit::divider(tokens)).child(line);
    if open && !check.output_tail.is_empty() {
        let mut out = roger_kit::scroll_area(ctx.ui, "card-loop-output-scroll", tokens)
            .with_test_id("card-loop-output")
            .with_label("Check output")
            .with_value(check.output_tail.clone())
            .with_background(tokens.bg_sidebar)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_sm)
            .child(Element::text(
                check.output_tail.trim_end(),
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            ));
        out.style.max_height = Dim::Px(220.0);
        out.style.padding = Edges::xy(10.0, 8.0);
        column = column.child(out);
    }
    Some(column)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Notice {
    Testing,
    Shipping,
    Conflicts,
    Queued,
    PushFailed,
    Ready,
    Resumed,
    Overridden,
    PassedWithBaseline,
}

pub(super) fn merge_notice(task: &OrchTask) -> Option<Notice> {
    let status = task.status;
    if task.merge_in_progress {
        return None;
    }
    Some(if status == OrchTaskStatus::Testing {
        Notice::Testing
    } else if status == OrchTaskStatus::Shipping {
        Notice::Shipping
    } else if task.conflict_resolution.is_some() && status == OrchTaskStatus::Running {
        Notice::Conflicts
    } else if task.merge_queued {
        Notice::Queued
    } else if task.merge_push_error.as_deref().is_some_and(|e| !e.is_empty()) {
        Notice::PushFailed
    } else if status == OrchTaskStatus::ReadyToShip
        && task.current_activity.as_deref().is_some_and(|a| !a.is_empty())
    {
        Notice::Ready
    } else if matches!(status, OrchTaskStatus::Paused | OrchTaskStatus::Queued) {
        return None;
    } else if is_resumed_after_restart(task) {
        Notice::Resumed
    } else if task.merged_at.is_some()
        && task
            .merge_check
            .as_ref()
            .is_some_and(|check| check.state == MergeCheckState::Overridden)
    {
        Notice::Overridden
    } else if task.merge_check.as_ref().is_some_and(|check| {
        check.state == MergeCheckState::Passed && !check.baseline_failures.is_empty()
    }) {
        Notice::PassedWithBaseline
    } else {
        return None;
    })
}

fn find_open_fix_main_task<'a>(ctx: &'a RenderCtx<'_>, task: &OrchTask) -> Option<&'a OrchTask> {
    let mut fallback = None;
    for candidate in &ctx.state.tasks {
        if candidate.id == task.id
            || matches!(
                candidate.status,
                OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
            )
            || candidate.merged_at.is_some()
        {
            continue;
        }
        if !candidate
            .work_key
            .as_deref()
            .is_some_and(|key| key.starts_with("main-health/"))
        {
            continue;
        }
        if task.project_id.is_some() && candidate.project_id == task.project_id {
            return Some(candidate);
        }
        if fallback.is_none() {
            fallback = Some(candidate);
        }
    }
    fallback
}

fn merge_banner(ctx: &RenderCtx<'_>, task: &OrchTask, notice: Notice) -> Option<Element> {
    let base = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .unwrap_or("main");
    let button = |id: &str, text: &str, variant, action: InspectorAction| {
        small_button(ctx, id, text, variant, None, action.into())
    };
    let cancel = || {
        button(
            "card-cancel-merge",
            "Cancel merge",
            ButtonVariant::Secondary,
            InspectorAction::CancelMerge(task.id.clone()),
        )
    };
    let cancellable = can_cancel_merge(task);
    let cancel_if_possible = || cancellable.then(cancel).into_iter().collect::<Vec<_>>();
    let notice_of = |tone, title: &str, message: &str, actions| {
        banner(ctx, "card-merge", tone, title, message, actions)
    };
    Some(match notice {
        Notice::Testing => {
            let message = if cancellable {
                format!("Ships into {base} when testing finishes.")
            } else {
                "Final checks are still running.".to_string()
            };
            let mut actions = Vec::new();
            if task.worktree_path.is_some() {
                actions.push(button(
                    "card-ship-now",
                    "Ship now",
                    ButtonVariant::Primary,
                    InspectorAction::ShipNow(task.id.clone()),
                ));
            }
            actions.extend(cancel_if_possible());
            notice_of(Tone::Accent, "Testing", &message, actions)
        }
        Notice::Shipping => {
            if !cancellable {
                return None;
            }
            let mut row = wrapping_row(8.0)
                .with_test_id("card-merge")
                .child(cancel());
            row.style = row.style.w_full().shrink(0.0);
            row
        }
        Notice::Overridden => notice_of(
            Tone::Warning,
            "Merged without passing tests",
            "You chose to merge although this thread's tests did not pass.",
            Vec::new(),
        ),
        Notice::PassedWithBaseline => {
            let n = task
                .merge_check
                .as_ref()
                .map_or(0, |check| check.baseline_failures.len());
            let actions = find_open_fix_main_task(ctx, task)
                .map(|fix_task| {
                    small_button(
                        ctx,
                        "card-open-fix-main",
                        "Open Fix main",
                        ButtonVariant::Secondary,
                        None,
                        UiAction::OpenThreadCard(fix_task.id.clone()),
                    )
                })
                .into_iter()
                .collect();
            notice_of(
                Tone::Warning,
                &format!("Passed · {base} already fails {n}"),
                "No new failures from this branch.",
                actions,
            )
        }
        Notice::Conflicts => {
            let message = if cancellable {
                format!(
                    "Merges into {base} once the conflicts are resolved and the checks pass."
                )
            } else {
                "Comes back for your review when the conflicts are resolved.".to_string()
            };
            notice_of(
                Tone::Accent,
                "Resolving conflicts",
                &message,
                cancel_if_possible(),
            )
        }
        Notice::Queued => notice_of(
            Tone::Accent,
            "Merge queued",
            &format!(
                "Ships into {base} after this thread finishes and its final checks end."
            ),
            vec![cancel()],
        ),
        Notice::PushFailed => notice_of(
            Tone::Warning,
            "Push to origin failed",
            task.merge_push_error.as_deref().unwrap_or_default(),
            vec![retry_push_button(ctx, task)],
        ),
        Notice::Ready => notice_of(
            Tone::Warning,
            "",
            &strip_status_refs(task.current_activity.as_deref().unwrap_or_default()),
            Vec::new(),
        ),
        Notice::Resumed => notice_of(
            Tone::Accent,
            "Resumed after restart",
            "Roger restarted while this thread was working, so it carried on by itself.",
            Vec::new(),
        ),
    })
}
