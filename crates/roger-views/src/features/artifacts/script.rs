use crate::features::inspector::terminal;
use crate::features::widgets::{banner, icon_button, loading, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, FontKind, FontWeight, IconKind, RichText, Role, ScriptsAction, Selectable,
    TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::{code::token_color, virtual_list, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::features::scripts::ScriptRun;
use roger_state::features::terminal::TerminalSession;
use roger_state::logic::threads::shell_script::{
    format_cwd_short, format_cwd_source_label, format_script_exit_status, is_shell_script_artifact,
};
use roger_state::logic::threads::task_run_helpers::{RunStatus, RunTone};
use roger_text::highlight::{highlight_line, Language};

const CODE_SIZE: f32 = 12.5;
const CODE_LINE_HEIGHT: f32 = 1.6;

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
            small_button(
                ctx,
                "script-copy-content",
                if copied { "Copied ✓" } else { "Copy" },
                ButtonVariant::Ghost,
                None,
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
            .h(height)
            .shrink(0.0)
            .px(12.0)
            .gap(8.0)
            .align(Align::Center)
            .clip(),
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
        bar = bar.child(
            small_button(
                ctx,
                "script-done",
                "Done — back to card",
                ButtonVariant::Secondary,
                Some(IconKind::Check),
                UiAction::CloseInspector,
            )
            .with_tooltip("Return to Decision Card to confirm your choice"),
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
    let mut meta = row(32.0)
        .with_test_id("script-meta")
        .child(Element::icon(IconKind::Terminal, tokens.text_muted, 11.0))
        .child(text_line(
            format!("Shell ({})", state.script_interpreter(artifact)),
            tokens.size_xs,
            tokens.text_secondary,
        ))
        .child(
            text_line(info.display_path, tokens.size_xs, tokens.text_muted)
                .with_test_id("script-path")
                .with_tooltip(info.display_path),
        )
        .child(text_line(count, tokens.size_xs, tokens.text_muted).with_test_id("script-lines"))
        .child(roger_kit::spacer());
    if !has_run {
        meta = meta.child(
            text_line(
                "Click Run in Terminal to execute — never auto-runs",
                tokens.size_xs,
                tokens.text_muted,
            )
            .with_test_id("script-safety"),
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
    let mut parts = vec![meta];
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
    let mut list = virtual_list(
        ctx.ui,
        &format!("script-source:{}", artifact.id),
        lines.len(),
        CODE_SIZE * CODE_LINE_HEIGHT,
        tokens,
        |index| code_line(ctx, artifact, index, lines[index].trim_end_matches('\r')),
    );
    list.style.flex_grow = 1.0;
    parts.push(
        list.with_label(format!("Shell script: {}", artifact.title))
            .selection_region(format!("script:{}", artifact.id)),
    );
    parts
}

fn code_line(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, index: usize, line: &str) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Mono,
        size: CODE_SIZE,
        weight: FontWeight::Regular,
        line_height: CODE_LINE_HEIGHT,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: true,
    };
    let number = TextStyle {
        color: tokens.text_muted,
        align: TextAlign::Right,
        wrap: false,
        ..style
    };
    let mut spans = Vec::new();
    let mut at = 0;
    let language = Language::from_fence("bash");
    for token in language.map_or_else(Vec::new, |l| highlight_line(line, l)) {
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
        key: format!("script:{}/{index}", artifact.id),
        brk: if index == 0 {
            BlockBreak::Paragraph
        } else {
            BlockBreak::Line
        },
        ..Default::default()
    };
    let mut gutter = Element::text((index + 1).to_string(), number);
    gutter.style.width = roger_layout::Dim::Px(38.0);
    gutter.style.flex_shrink = 0.0;
    let mut code = Element::rich_text(RichText::new(&style, spans)).with_selectable(select);
    code.style.flex_grow = 1.0;
    code.style.min_width = roger_layout::Dim::Px(0.0);
    Element::row(Role::ListItem)
        .with_test_id(format!("script-line-{}", index + 1))
        .with_label(line)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .px(20.0)
                .gap(14.0)
                .align(Align::Start),
        )
        .child(gutter)
        .child(code)
}
