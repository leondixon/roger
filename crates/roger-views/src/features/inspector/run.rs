use crate::features::widgets::{empty_state, loading, small_button};
use crate::main_view::RenderCtx;
use roger_core::{FontWeight, IconKind, NativeAction, Role, UiAction};
use roger_kit::{badge, label, mono_line, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchTask, RunCommand, StartTaskTestRunBody, TaskTestRun};
use roger_state::logic::threads::task_run_helpers::{
    format_run_status, format_run_url_label, format_short_run_cwd, run_target_source_badge,
    safe_run_http_url, RunStatus, RunTone,
};

const MAX_COMMAND_CHARS: usize = 56;

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let run = state.features.inspector.runs.get(&task.id);
    let starting = state.is_loading(RunCommand::Start {
        task_id: task.id.clone(),
        body: StartTaskTestRunBody::default(),
    });
    let loading_run = state.is_loading(RunCommand::Current {
        task_id: task.id.clone(),
    });
    let body = match run {
        Some(run) => super::terminal::view(ctx, &run.terminal_id),
        None if starting => loading(ctx, "run-starting", "Starting test run…"),
        None if loading_run => loading(ctx, "run-loading", "Loading test run…"),
        None => empty_state(
            ctx,
            "run-empty",
            "No active test run",
            "Start a run command from the review card to stream live logs here.",
            vec![back_to_card(ctx)],
        ),
    };
    Element::column(Role::Region)
        .with_test_id("run-view")
        .with_label("Run to test")
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .child(subbar(ctx, task, run, starting))
        .child(roger_kit::divider(ctx.tokens))
        .child(body)
}

fn effective_run(ctx: &RenderCtx<'_>, run: &TaskTestRun) -> TaskTestRun {
    let mut run = run.clone();
    let session = ctx.state.features.terminal.sessions.get(&run.terminal_id);
    if let Some(session) = session.filter(|session| session.exited) {
        run.status = "exited".to_string();
        run.exit_code = session.exit_code.or(run.exit_code);
    }
    run
}

fn subbar(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    run: Option<&TaskTestRun>,
    starting: bool,
) -> Element {
    let tokens = ctx.tokens;
    let run = run.map(|run| effective_run(ctx, run));
    let mut left = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .grow(1.0)
            .shrink(1.0)
            .min_w(0.0)
            .gap(8.0)
            .align(Align::Center)
            .clip(),
    );
    let command = |text: &str| {
        mono_line(clip(text), tokens.size_xs, tokens.text_primary)
            .with_test_id("run-command")
            .with_value(text)
    };
    match &run {
        Some(run) => {
            left = left
                .child(badge(
                    run_target_source_badge(run.source),
                    Tone::Muted,
                    tokens,
                ))
                .child(command(&run.command).with_tooltip(run.command.clone()));
            let cwd = format_short_run_cwd(&run.cwd, run.cwd_rel.as_deref());
            if !cwd.is_empty() {
                left = left.child(folder_pill(ctx, "run-cwd", &cwd, &run.cwd));
            }
        }
        None => left = left.child(command(&task.title)),
    }

    let mut right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().shrink(0.0).gap(8.0).align(Align::Center));
    if run.is_some() || starting {
        let status = format_run_status(run.as_ref(), starting);
        right = right.child(status_pill(ctx, "run-status", &status));
    }
    if let Some((url, text)) = run
        .as_ref()
        .and_then(|run| run.detected_url.as_deref())
        .and_then(|raw| Some((safe_run_http_url(raw)?, format_run_url_label(raw)?)))
    {
        right = right.child(
            small_button(
                ctx,
                "run-open-url",
                text,
                ButtonVariant::Secondary,
                Some(IconKind::ExternalLink),
                UiAction::Native(NativeAction::OpenExternal(url.to_string())),
            )
            .with_tooltip(format!("Open {url}")),
        );
    }
    if let Some(run) = &run {
        if !starting {
            right = right.child(
                small_button(
                    ctx,
                    "run-restart",
                    "Restart",
                    ButtonVariant::Secondary,
                    Some(IconKind::Refresh),
                    UiAction::Run(Box::new(
                        RunCommand::Start {
                            task_id: task.id.clone(),
                            body: restart_body(run),
                        }
                        .into(),
                    )),
                )
                .with_tooltip("Restart test run"),
            );
        }
        if run.status == "running" {
            let command = RunCommand::Stop {
                task_id: task.id.clone(),
                run_id: Some(run.id.clone()),
            };
            let stopping = ctx.state.is_loading(command.clone());
            right = right.child(
                small_button(
                    ctx,
                    "run-stop",
                    if stopping { "Stopping…" } else { "Stop" },
                    ButtonVariant::Danger,
                    Some(IconKind::Stop),
                    UiAction::Run(Box::new(command.into())),
                )
                .with_tooltip("Stop running process")
                .with_disabled(stopping),
            );
        }
    }
    right = right.child(
        back_to_card(ctx).with_tooltip("Close viewer and keep app running in the background"),
    );

    Element::row(Role::Region)
        .with_test_id("run-toolbar")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .px(14.0)
                .py(6.0)
                .gap(10.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .child(left)
        .child(right)
}

fn restart_body(run: &TaskTestRun) -> StartTaskTestRunBody {
    StartTaskTestRunBody {
        target_id: Some(run.target_id.clone()),
        command: Some(run.command.clone()),
        label: Some(run.label.clone()),
        cwd_rel: run.cwd_rel.clone(),
        url: run.detected_url.clone(),
        source: Some(run.source),
        ..Default::default()
    }
}

fn back_to_card(ctx: &RenderCtx<'_>) -> Element {
    small_button(
        ctx,
        "run-back",
        "Back to card",
        ButtonVariant::Secondary,
        Some(IconKind::ChevronLeft),
        UiAction::CloseInspector,
    )
}

pub fn folder_pill(ctx: &RenderCtx<'_>, test_id: &str, short: &str, full: &str) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_test_id(test_id)
        .with_label(short)
        .with_value(full)
        .with_tooltip(full)
        .with_style(LayoutStyle::row().shrink(0.0).gap(5.0).align(Align::Center))
        .child(Element::icon(IconKind::Folder, tokens.text_muted, 11.0))
        .child(mono_line(short, tokens.size_xs, tokens.text_muted))
}

pub fn status_pill(ctx: &RenderCtx<'_>, test_id: &str, status: &RunStatus) -> Element {
    let tone = match status.tone {
        RunTone::Running => Tone::Accent,
        RunTone::Success => Tone::Success,
        RunTone::Error => Tone::Danger,
        RunTone::Idle => Tone::Muted,
    };
    let (background, _, foreground) = tone.colors(ctx.tokens);
    Element::row(Role::Badge)
        .with_test_id(test_id)
        .with_label(status.label.to_string())
        .with_style(
            LayoutStyle::row()
                .shrink(0.0)
                .px(8.0)
                .py(2.0)
                .align(Align::Center),
        )
        .with_background(background)
        .with_radius(999.0)
        .child(label(
            status.label.to_string(),
            ctx.tokens.size_xs,
            FontWeight::Medium,
            foreground,
        ))
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_COMMAND_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}
