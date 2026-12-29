use super::lines;
use crate::features::inspector::terminal;
use crate::features::widgets::{banner, icon_button, loading, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{Border, Edges, FontWeight, IconKind, Role, ScriptsAction, UiAction};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::features::scripts::ScriptRun;
use roger_state::features::terminal::TerminalSession;
use roger_state::logic::threads::shell_script::{
    format_cwd_short, format_cwd_source_label, format_script_exit_status, is_shell_script_artifact,
};
use roger_state::logic::threads::task_run_helpers::{RunStatus, RunTone};
use roger_text::highlight::Language;

pub fn header_actions(
    ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    artifact: &OrchArtifact,
) -> Vec<Element> {
    let state = ctx.state;
    let content = state.artifact_text(&artifact.id);
    if !is_shell_script_artifact(artifact, content) {
        return Vec::new();
    }
    let mut actions = Vec::new();
    if content.is_some() {
        let copied = state.is_copied(&format!("script-content:{}", artifact.id));
        actions.push(
            super::export::xs_button(
                ctx,
                "script-copy-content",
                if copied { "Copied" } else { "Copy" },
                if copied {
                    IconKind::Check
                } else {
                    IconKind::Copy
                },
                false,
                ScriptsAction::CopyContent(artifact.id.clone()).into(),
            )
            .with_label("Copy script content")
            .with_tooltip("Copy script content"),
        );
    }
    let holds_terminal = state
        .script_run(&artifact.id)
        .is_some_and(|run| run.starting || run.terminal_id.is_some());
    if content.is_some() && !holds_terminal {
        actions.push(
            small_button(
                ctx,
                "script-run",
                "Run in Terminal",
                ButtonVariant::Primary,
                Some(IconKind::Play),
                run(artifact, false),
            )
            .with_tooltip("Run script in embedded interactive terminal"),
        );
    }
    actions
}

pub fn build(ctx: &RenderCtx<'_>, _task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let content = match super::text(ctx, artifact) {
        Ok(content) => content,
        Err(state) => return *state,
    };
    let script = ctx.state.script_run(&artifact.id);
    let mut column = Element::column(Role::Region)
        .with_test_id("script-view")
        .with_label(artifact.title.clone())
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .with_background(ctx.tokens.bg_chat);
    let Some(script) = script else {
        return column.children(source(ctx, artifact, content, false));
    };
    column = column.child(toolbar(ctx, artifact, script));
    if script.showing_terminal {
        column.child(terminal_pane(ctx, artifact, script))
    } else {
        column.children(source(ctx, artifact, content, true))
    }
}

fn run(artifact: &OrchArtifact, reuse_folder: bool) -> UiAction {
    ScriptsAction::Run {
        artifact_id: artifact.id.clone(),
        reuse_folder,
    }
    .into()
}

fn row(height: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_h(height)
            .min_w(0.0)
            .shrink(0.0)
            .px(12.0)
            .py(5.0)
            .gap(8.0)
            .align(Align::Center)
            .wrapping(),
    )
}

fn session<'a>(ctx: &RenderCtx<'a>, script: &ScriptRun) -> Option<&'a TerminalSession> {
    let id = script.terminal_id.as_deref()?;
    ctx.state.features.terminal.sessions.get(id)
}

fn tab(ctx: &RenderCtx<'_>, test_id: &str, text: String, terminal: bool, shown: bool) -> Element {
    let variant = if terminal == shown {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Ghost
    };
    let action = ScriptsAction::ShowTerminal(terminal).into();
    small_button(ctx, test_id, text, variant, None, action)
        .with_role(Role::Tab)
        .with_selected(terminal == shown)
}

fn toolbar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, script: &ScriptRun) -> Element {
    let tokens = ctx.tokens;
    let session = session(ctx, script);
    let running = session.is_some_and(|session| !session.exited);
    let exit_code = session.and_then(|session| session.exit_code);
    let shown = script.showing_terminal;
    let badge = match exit_code {
        _ if script.starting => " …",
        _ if running => " ●",
        Some(0) => " ✓",
        Some(_) => " !",
        None => "",
    };
    let tabs = Element::row(Role::TabList)
        .with_label("Switch between script source and embedded terminal")
        .with_style(LayoutStyle::row().gap(2.0).shrink(0.0))
        .arrow_navigation(true)
        .child(tab(
            ctx,
            "script-tab-source",
            "Script source".into(),
            false,
            shown,
        ))
        .child(tab(
            ctx,
            "script-tab-terminal",
            format!("Terminal{badge}"),
            true,
            shown,
        ));
    let mut bar = row(38.0)
        .with_test_id("script-toolbar")
        .with_background(tokens.bg_surface)
        .child(tabs);
    if let Some(folder) = &script.folder {
        let full = format!(
            "{}: {folder}",
            format_cwd_source_label(&script.folder_source)
        );
        let short = format_cwd_short(folder);
        bar = bar.child(terminal::folder_pill(ctx, "script-folder", &short, &full));
    }
    bar = bar.child(roger_kit::spacer());
    if script.error.is_none() {
        let status = if script.starting {
            RunStatus::new(RunTone::Running, "Starting…")
        } else {
            let status = if running { "running" } else { "exited" };
            format_script_exit_status(status, exit_code)
        };
        bar = bar.child(terminal::status_pill(ctx, "script-status", &status));
    }
    if running {
        bar = bar.child(
            small_button(
                ctx,
                "script-stop",
                "Stop",
                ButtonVariant::Danger,
                Some(IconKind::Stop),
                ScriptsAction::Stop.into(),
            )
            .with_tooltip("Send Ctrl+C to stop running script"),
        );
    } else if !script.starting {
        bar = bar.child(
            small_button(
                ctx,
                "script-rerun",
                "Re-run",
                ButtonVariant::Secondary,
                Some(IconKind::Refresh),
                run(artifact, true),
            )
            .with_tooltip("Run script again in a fresh terminal"),
        );
    }
    if !running && !script.starting && exit_code == Some(0) {
        let (ok_bg, ok_border, ok_fg) = Tone::Success.colors(tokens);
        let hovered = ctx.is_hovered("script-done");
        bar = bar.child(
            Element::row(Role::Button)
                .with_test_id("script-done")
                .with_label("Done — back to card")
                .with_tooltip("Return to Decision Card to confirm your choice")
                .with_style(
                    LayoutStyle::row()
                        .h(26.0)
                        .px(9.0)
                        .gap(5.0)
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if hovered {
                    ok_bg.with_alpha(0.26)
                } else {
                    ok_bg
                })
                .with_border(roger_core::Border::new(1.0, ok_border))
                .with_radius(tokens.radius_sm)
                .with_action(UiAction::CloseInspector)
                .with_focusable(true)
                .with_focused(ctx.is_focused("script-done"))
                .with_cursor(roger_core::CursorKind::Pointer)
                .child(Element::icon(IconKind::Check, ok_fg, 12.0))
                .child(roger_kit::label(
                    "Done — back to card",
                    tokens.size_xs,
                    roger_core::FontWeight::Medium,
                    ok_fg,
                )),
        );
    }
    bar.child(
        icon_button(
            ctx,
            "script-close",
            "Close embedded terminal",
            IconKind::X,
            ScriptsAction::Close.into(),
        )
        .with_tooltip("Close terminal"),
    )
}

fn terminal_pane(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, script: &ScriptRun) -> Element {
    if let Some(error) = &script.error {
        let retry = small_button(
            ctx,
            "script-retry",
            "Try again",
            ButtonVariant::Secondary,
            Some(IconKind::Play),
            run(artifact, false),
        );
        return banner(
            ctx,
            "script-error",
            Tone::Danger,
            "Couldn’t start terminal",
            error,
            vec![retry],
        );
    }
    match &script.terminal_id {
        Some(id) => terminal::view(ctx, id),
        None => loading(ctx, "script-starting", "Starting interactive terminal…"),
    }
}

fn source(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    content: &str,
    has_run: bool,
) -> Vec<Element> {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let info = state.script_source(artifact);
    let lines: Vec<&str> = content.split('\n').collect();
    let count = match lines.len() {
        1 => "1 line".to_string(),
        n => format!("{n} lines"),
    };
    let lang_tag = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Terminal, tokens.text_secondary, 11.0))
        .child(label(
            format!("Shell ({})", state.script_interpreter(artifact)),
            tokens.size_2xs,
            FontWeight::SemiBold,
            tokens.text_secondary,
        ));
    let mut meta = Element::row(Role::Region)
        .with_test_id("script-meta")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .padding(Edges::xy(18.0, 8.0))
                .gap(8.0)
                .align(Align::Center)
                .wrapping(),
        )
        .with_background(tokens.bg_chat)
        .child(lang_tag)
        .child(
            roger_kit::mono_line(info.display_path, tokens.size_xs, tokens.text_secondary)
                .ellipsis()
                .with_test_id("script-path")
                .with_tooltip(info.display_path),
        )
        .child(
            roger_kit::mono_line(count, tokens.size_2xs, tokens.text_muted)
                .with_test_id("script-lines"),
        )
        .child(roger_kit::spacer());
    if !has_run {
        meta = meta.child(
            text_line(
                "Click Run in Terminal to execute — never auto-runs",
                tokens.size_2xs,
                tokens.text_muted,
            )
            .with_test_id("script-safety")
            .ellipsis(),
        );
    }
    if let Some(command) = state.script_command(artifact) {
        let copied = state.is_copied(&format!("script-command:{}", artifact.id));
        meta = meta.child(
            small_button(
                ctx,
                "script-copy-command",
                if copied { "Copied ✓" } else { "Copy command" },
                ButtonVariant::Ghost,
                None,
                ScriptsAction::CopyCommand(artifact.id.clone()).into(),
            )
            .with_label("Copy command")
            .with_tooltip(command),
        );
    }
    let mut parts = vec![meta, roger_kit::divider(tokens)];
    if info.truncated {
        parts.push(banner(
            ctx,
            "script-truncated",
            Tone::Warning,
            "Preview truncated to the first 512 KB of the script.",
            "",
            Vec::new(),
        ));
    }
    parts.push(lines::list(
        ctx,
        lines::Code {
            list: &format!("script-source:{}", artifact.id),
            row: "script-line",
            label: format!("Shell script: {}", artifact.title),
            numbered: true,
            language: Language::from_fence("bash"),
            marked: None,
        },
        &lines,
    ));
    parts
}
