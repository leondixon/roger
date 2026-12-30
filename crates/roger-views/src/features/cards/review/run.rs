use super::{disabled, line, section, Card};
use crate::features::inspector::terminal::{folder_pill, status_pill};
use crate::features::widgets::{banner, icon_button};
use roger_core::{
    AnchorTo, Border, FontWeight, IconKind, InspectorTab, NativeAction, Role, RunToTestAction,
    UiAction, UiCommand,
};
use roger_kit::{
    label, menu, split_wrapping_row, text_field, wrapping_row, ButtonVariant, FieldProps, MenuItem,
    Tone,
};
use roger_layout::{Element, Justify, LayoutStyle, Placement};
use roger_protocol::{ResolvedRunTarget, TaskTestRun};
use roger_state::features::run_to_test::run_command_field;
use roger_state::logic::threads::task_run_helpers::{
    format_run_status, format_run_url_label, run_target_confirm_heading, run_target_source_badge,
    safe_run_http_url,
};

const MENU: &str = "card-run-menu";
const CARET: &str = "card-run-choose";

impl Card<'_, '_> {
    pub(super) fn run_section(&self, has_other_pills: bool) -> Option<Element> {
        let state = self.ctx.state;
        if !state.run_eligible(self.task, &self.facts) {
            return None;
        }
        let card = state.run_card(&self.task.id);
        if let Some(target) = card.and_then(|card| card.confirming.as_ref()) {
            let remember = card.is_some_and(|card| card.remember);
            let error = card.and_then(|card| card.error.as_deref());
            return Some(self.run_confirm(target, remember, error));
        }
        if let Some(error) = card.and_then(|card| card.error.as_deref()) {
            return Some(self.run_error(error));
        }
        let starting = state.run_starting(&self.task.id);
        let run = state.card_run(&self.task.id);
        if starting || run.is_some() {
            return Some(self.run_strip(run.as_deref(), starting));
        }
        if has_other_pills {
            return None;
        }
        let pill = self.run_pill()?;
        Some(section().child(pill.0).children(pill.1))
    }

    pub(super) fn leading_run_pill(&self) -> Option<(Element, Option<Element>)> {
        let state = self.ctx.state;
        let id = &self.task.id;
        let card = state.run_card(id);
        let busy = card.is_some_and(|card| card.confirming.is_some() || card.error.is_some());
        let eligible = state.run_eligible(self.task, &self.facts);
        if !eligible || busy || state.run_starting(id) || state.card_run(id).is_some() {
            return None;
        }
        self.run_pill()
    }

    fn run_pill(&self) -> Option<(Element, Option<Element>)> {
        let ctx = self.ctx;
        let primary = ctx.state.primary_run_target(&self.task.id)?;
        let targets = ctx.state.run_targets(&self.task.id);
        let choose = |target: &ResolvedRunTarget| {
            UiAction::from(RunToTestAction::Choose {
                task_id: self.id(),
                target_id: target.id.clone(),
            })
        };
        let title = format!(
            "{} ({}): {}",
            primary.label,
            run_target_source_badge(primary.source),
            primary.command
        );
        let run = self
            .button(
                "card-run-test",
                "Run to test",
                ButtonVariant::Secondary,
                Some(IconKind::Play),
                choose(primary),
            )
            .with_tooltip(title);
        let mut row = line().child(run);
        if targets.len() < 2 {
            return Some((row, None));
        }
        let toggle = UiAction::Ui(UiCommand::TogglePopover {
            id: MENU.to_string(),
            anchor: AnchorTo::Node(CARET.to_string()),
        });
        row = row.child(icon_button(
            ctx,
            CARET,
            "Choose run target",
            IconKind::ChevronDown,
            toggle,
        ));
        let items = targets
            .iter()
            .map(|target| {
                let badge = run_target_source_badge(target.source);
                let mut hint = format!("{badge} · {}", target.command);
                if let Some(cwd) = target.cwd_rel.as_deref().filter(|cwd| !cwd.is_empty()) {
                    hint = format!("{hint} · {cwd}");
                }
                let id = format!("card-run-target-{}", target.id);
                let mut item = MenuItem::new(id, &target.label, choose(target));
                item.hint = Some(hint);
                item
            })
            .collect();
        let list = menu(ctx.ui, MENU, Placement::default(), items, ctx.tokens);
        Some((row, list))
    }

    fn run_confirm(
        &self,
        target: &ResolvedRunTarget,
        remember: bool,
        error: Option<&str>,
    ) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let task_id = self.id();
        let field = run_command_field(&task_id);
        let starting = ctx.state.run_starting(&task_id);
        let command = ctx.state.field_text(&field);
        let confirm = UiAction::from(RunToTestAction::Confirm(task_id.clone()));
        let cancel = UiAction::from(RunToTestAction::Cancel(task_id.clone()));

        let mut head = split_wrapping_row(8.0).child(
            wrapping_row(6.0)
                .child(label(
                    run_target_confirm_heading(target.source),
                    11.0,
                    FontWeight::SemiBold,
                    tokens.text_secondary,
                ))
                .child(
                    label(&target.label, 12.5, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
                ),
        );
        head.style.flex_shrink = 0.0;
        if let Some(cwd) = target.cwd_rel.as_deref().filter(|cwd| !cwd.is_empty()) {
            head = head.child(
                folder_pill(ctx, "card-run-cwd", cwd, cwd)
                    .with_tooltip(format!("Working directory: {cwd}")),
            );
        }

        let input = text_field(
            ctx.ui,
            &field,
            FieldProps {
                value: Some(command),
                on_submit: Some(confirm.clone()),
                ..FieldProps::default()
            },
            tokens,
        )
        .with_label("Command to run")
        .with_disabled(starting);
        let input = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().px(10.0).py(6.0).shrink(0.0))
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_strong))
            .with_radius(8.0)
            .child(input);

        let mut foot = split_wrapping_row(8.0);
        foot.style.flex_shrink = 0.0;
        let mut has_left = false;
        if target.trusted {
            has_left = true;
            foot = foot.child(
                label(
                    "Trusted repo command",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )
                .ellipsis(),
            );
        } else if self.task.project_id.is_some() {
            has_left = true;
            let toggle = UiAction::from(RunToTestAction::ToggleRemember(task_id.clone()));
            let icon = remember.then_some(IconKind::Check);
            let text = "Save to repo settings (one-click next time)";
            let save = self
                .button("card-run-remember", text, ButtonVariant::Ghost, icon, toggle)
                .with_checked(Some(remember));
            foot = foot.child(disabled(save, starting));
        }
        if !has_left {
            foot.style.justify_content = Justify::End;
        }
        let dismiss = self.button(
            "card-run-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            cancel.clone(),
        );
        let now = self.button(
            "card-run-now",
            if starting { "Starting…" } else { "Run now" },
            ButtonVariant::Primary,
            Some(IconKind::Play),
            confirm,
        );
        foot = foot.child(
            wrapping_row(8.0)
                .child(disabled(dismiss, starting))
                .child(disabled(now, starting || command.trim().is_empty())),
        );

        let mut panel = section()
            .with_test_id("card-run-confirm")
            .with_label("Confirm run command")
            .on_escape(cancel)
            .child(head);
        if let Some(error) = error {
            panel = panel.child(banner(
                ctx,
                "card-run-confirm-error",
                Tone::Danger,
                "",
                error,
                Vec::new(),
            ));
        }
        panel.child(input).child(foot)
    }

    fn run_error(&self, error: &str) -> Element {
        let ctx = self.ctx;
        let mut actions = Vec::new();
        if let Some(target) = ctx.state.primary_run_target(&self.task.id) {
            let retry = RunToTestAction::Choose {
                task_id: self.id(),
                target_id: target.id.clone(),
            };
            actions.push(self.button(
                "card-run-retry",
                "Retry",
                ButtonVariant::Secondary,
                None,
                retry,
            ));
        }
        actions.push(icon_button(
            ctx,
            "card-run-error-dismiss",
            "Dismiss",
            IconKind::X,
            RunToTestAction::DismissError(self.id()).into(),
        ));
        section().child(banner(
            ctx,
            "card-run-error",
            Tone::Danger,
            "",
            error,
            actions,
        ))
    }

    fn run_strip(&self, run: Option<&TaskTestRun>, starting: bool) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let status = format_run_status(run, starting);
        let primary = ctx.state.primary_run_target(&self.task.id);
        let name = run
            .map(|run| run.label.as_str())
            .or_else(|| primary.map(|target| target.label.as_str()))
            .unwrap_or("Test run");
        let title = run.map_or_else(
            || "Starting test run".to_string(),
            |run| format!("{} ({})", run.command, run.cwd),
        );
        let mut left = wrapping_row(6.0)
            .child(status_pill(ctx, "card-run-status", &status))
            .child(
                label(name, 12.0, FontWeight::Medium, tokens.text_primary)
                    .ellipsis()
                    .with_test_id("card-run-name")
                    .with_tooltip(title),
            );
        let detected = run.and_then(|run| run.detected_url.as_deref());
        if let Some((url, text)) =
            detected.and_then(|raw| Some((safe_run_http_url(raw)?, format_run_url_label(raw)?)))
        {
            let open = UiAction::Native(NativeAction::OpenExternal(url.to_string()));
            left = left.child(
                self.button(
                    "card-run-url",
                    text,
                    ButtonVariant::Ghost,
                    Some(IconKind::ExternalLink),
                    open,
                )
                .with_tooltip(format!("Open {url}")),
            );
        }
        let mut right = wrapping_row(6.0);
        if run.is_some() {
            let logs = UiAction::OpenInspector {
                task_id: self.id(),
                tab: InspectorTab::Run,
            };
            right = right.child(
                self.button(
                    "card-run-logs",
                    "Logs",
                    ButtonVariant::Ghost,
                    Some(IconKind::Terminal),
                    logs,
                )
                .with_tooltip("Open live terminal logs"),
            );
        }
        if !starting {
            right = right.child(
                self.button(
                    "card-run-restart",
                    "Restart",
                    ButtonVariant::Ghost,
                    Some(IconKind::Refresh),
                    RunToTestAction::Restart(self.id()),
                )
                .with_tooltip("Restart test run"),
            );
        }
        match run {
            Some(run) if run.status == "running" => {
                right = right.child(
                    self.button(
                        "card-run-stop",
                        "Stop",
                        ButtonVariant::Danger,
                        Some(IconKind::Stop),
                        RunToTestAction::Stop(self.id()),
                    )
                    .with_tooltip("Stop running process"),
                );
            }
            Some(_) if !starting => {
                right = right.child(icon_button(
                    ctx,
                    "card-run-dismiss",
                    "Dismiss run status",
                    IconKind::X,
                    RunToTestAction::Dismiss(self.id()).into(),
                ));
            }
            _ => {}
        }
        let mut row = split_wrapping_row(8.0).child(left).child(right);
        row.style.flex_shrink = 0.0;
        section()
            .with_test_id("card-run-strip")
            .child(row)
    }
}
