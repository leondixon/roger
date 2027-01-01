use super::widgets::{column, fill, row, tone_fg, wrapping_row, BtnSize, View};
use crate::features::shell::{dialog_modal, DialogSpec};
use crate::main_view::RenderCtx;
use roger_core::{Border, FontWeight, IconKind, Role, UiAction};
use roger_kit::{button, divider, label, paragraph, ButtonVariant, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    TransferReport, TransferState, TransferStatus, TransferStep, TransferStepName,
    TransferStepState,
};
use roger_state::features::settings::{
    TransferPhase, ACTION_TRANSFER_CANCEL, ACTION_TRANSFER_CHECK, ACTION_TRANSFER_CONFIRM,
    ACTION_TRANSFER_DEMO_NEXT, ACTION_TRANSFER_DISMISS, ACTION_TRANSFER_PICK,
    ACTION_TRANSFER_SAVE,
};

const CONFIRM_MODAL: &str = "hub-transfer-confirm";

fn custom(action: &str) -> UiAction {
    UiAction::Custom(action.to_string())
}

fn block(test_id: &str) -> Element {
    column(8.0)
        .with_test_id(test_id)
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
}

fn line(test_id: &str, text: &str, color: roger_core::Color) -> Element {
    paragraph(text, 12.0, color, 1.45)
        .with_test_id(test_id)
        .with_label(text.to_string())
}

pub(super) fn section(view: &View<'_>) -> Vec<Element> {
    let transfer = &view.state.features.settings.transfer;
    let mut blocks = Vec::new();
    if let Some(status) = &transfer.status {
        blocks.push(progress(view, status));
    }
    let offered = view.state.machine_role() == roger_protocol::MachineRole::Hub
        && !view.state.features.settings.hub.connected
        && !view.state.workers.is_empty()
        && !view.state.hub_transfer_locked()
        && transfer
            .status
            .as_ref()
            .is_none_or(|status| status.state != TransferState::Done);
    if offered {
        blocks.push(offer(view));
    }
    if blocks.is_empty() && matches!(transfer.phase, TransferPhase::Starting { .. }) {
        blocks.push(line(
            "hub-transfer-starting",
            "Starting the transfer…",
            view.tokens.text_secondary,
        ));
    }
    blocks
        .into_iter()
        .flat_map(|block| [divider(view.tokens), block])
        .collect()
}

fn offer(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let Some(target) = state.hub_transfer_target() else {
        return block("hub-transfer-offer");
    };
    let phase = &state.features.settings.transfer.phase;
    let checking = matches!(phase, TransferPhase::Checking { .. });
    let button = if checking {
        view.disabled_button_sized(
            "hub-transfer",
            "Checking…",
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else {
        view.button(
            "hub-transfer",
            &format!("Transfer hub to {}", target.name),
            ButtonVariant::Primary,
            None,
            custom(ACTION_TRANSFER_CHECK),
        )
    };
    let mut offer = block("hub-transfer-offer").child(view.setting_custom(
        "Always-on hub",
        "Move your threads, settings and workers to a machine that stays on.",
        button,
        true,
    ));
    if state.workers.len() > 1 {
        let options = state
            .workers
            .iter()
            .map(|worker| {
                let pick = custom(&format!("{ACTION_TRANSFER_PICK}{}", worker.id));
                (worker.name.as_str(), worker.id.as_str(), pick)
            })
            .collect();
        offer = offer.child(wrapping_row(8.0).child(view.segmented_xs(
            "hub-transfer-pick",
            "Machine to become the hub",
            options,
            &target.id.as_str(),
        )));
    }
    match phase {
        TransferPhase::Checking { .. } => offer.child(line(
            "hub-transfer-checking",
            "Checking both machines. This can take up to a minute.",
            tokens.text_secondary,
        )),
        TransferPhase::Checked(report) if !report.passed() => offer.child(failures(view, report)),
        TransferPhase::Refused(message) => offer
            .child(
                view.error(message)
                    .with_test_id("hub-transfer-refused")
                    .with_label(message.clone()),
            )
            .child(line(
                "hub-transfer-unchanged",
                "Nothing was changed.",
                tokens.text_secondary,
            ))
            .child(retry(view)),
        _ => offer,
    }
}

fn retry(view: &View<'_>) -> Element {
    row(0.0).child(fill(0.0)).child(view.card_button(
        "hub-transfer-retry",
        "Check again",
        ButtonVariant::Secondary,
        Some(IconKind::Refresh),
        custom(ACTION_TRANSFER_CHECK),
    ))
}

fn marked(view: &View<'_>, icon: IconKind, tone: Tone, title: &str, detail: &[&str]) -> Element {
    let tokens = view.tokens;
    let mut text = fill(2.0).child(
        label(title, 12.5, FontWeight::Medium, tokens.text_primary).ellipsis(),
    );
    for part in detail {
        text = text.child(paragraph(*part, 11.5, tokens.text_secondary, 1.4));
    }
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Start)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(Element::icon(icon, tone_fg(tone, tokens), 14.0))
        .child(text)
}

fn warnings(tokens: &roger_core::ResolvedTokens, report: &TransferReport) -> Vec<Element> {
    report
        .warnings
        .iter()
        .enumerate()
        .map(|(index, warning)| {
            line(
                &format!("hub-transfer-warning-{index}"),
                warning,
                tokens.warning,
            )
        })
        .collect()
}

fn failures(view: &View<'_>, report: &TransferReport) -> Element {
    let mut list = block("hub-transfer-failures").child(
        label(
            format!("{} can't become the hub yet", report.target),
            12.5,
            FontWeight::SemiBold,
            view.tokens.text_strong,
        )
        .ellipsis(),
    );
    for (index, check) in report.checks.iter().enumerate().filter(|(_, c)| !c.ok) {
        let fix = check.fix.as_deref().map(|fix| format!("Fix: {fix}"));
        let detail: Vec<&str> = [Some(check.detail.as_str()), fix.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let spoken = format!("{}: {}", check.name, detail.join(" "));
        list = list.child(
            marked(view, IconKind::X, Tone::Danger, &check.name, &detail)
                .with_test_id(format!("hub-transfer-check-{index}"))
                .with_label(spoken),
        );
    }
    list.children(warnings(view.tokens, report))
    .child(line(
        "hub-transfer-unchanged",
        "Nothing was changed.",
        view.tokens.text_secondary,
    ))
    .child(retry(view))
}

fn step_mark(state: TransferStepState) -> (IconKind, Tone, &'static str) {
    match state {
        TransferStepState::Waiting | TransferStepState::Unknown => {
            (IconKind::CircleDot, Tone::Muted, "waiting")
        }
        TransferStepState::Running => (IconKind::Loader2, Tone::Accent, "running"),
        TransferStepState::Done => (IconKind::Check, Tone::Success, "done"),
        TransferStepState::Failed => (IconKind::X, Tone::Danger, "failed"),
        TransferStepState::Undone => (IconKind::RotateCcw, Tone::Warning, "undone"),
    }
}

fn headline(status: &TransferStatus) -> (Tone, String) {
    let target = &status.target;
    match status.state {
        TransferState::Running => (Tone::Accent, format!("Moving the hub to {target}…")),
        TransferState::RollingBack => (Tone::Warning, "Undoing the transfer…".to_string()),
        TransferState::RolledBack => (Tone::Warning, "Your old setup is back.".to_string()),
        TransferState::WaitingToUndo => (
            Tone::Warning,
            format!(
                "Waiting for {target} to undo the transfer. Workers stay off on this computer until then. To stop its hub by hand, run `roger-backend hub uninstall` on it; the undo finishes once this computer reaches it."
            ),
        ),
        TransferState::Done => (Tone::Success, format!("{target} is the hub now.")),
        TransferState::Unknown => (
            Tone::Warning,
            "Update Roger to see how the transfer went.".to_string(),
        ),
    }
}

fn step_rows(view: &View<'_>, status: &TransferStatus) -> Vec<Element> {
    TransferStepName::ALL
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let step = status
                .steps
                .iter()
                .find(|step| step.name == name)
                .cloned()
                .unwrap_or(TransferStep {
                    name,
                    ..TransferStep::default()
                });
            let (icon, tone, word) = step_mark(step.state);
            let detail: Vec<&str> = step.detail.as_deref().into_iter().collect();
            marked(view, icon, tone, name.label(), &detail)
                .with_test_id(format!("hub-transfer-step-{index}"))
                .with_label(format!("{}: {word}", name.label()))
                .with_value(detail.join(" "))
        })
        .collect()
}

fn progress(view: &View<'_>, status: &TransferStatus) -> Element {
    let (tone, text) = headline(status);
    let mut card = block("hub-transfer-progress").child(
        view.banner_simple(tone, &text, None)
            .with_role(Role::Status)
            .with_test_id("hub-transfer-state")
            .with_label(text.clone()),
    );
    card = card.children(step_rows(view, status));
    if let Some(problem) = &status.failure {
        let message = format!("{} Fix: {}", problem.what, problem.fix);
        card = card.child(
            view.error(&message)
                .with_test_id("hub-transfer-failure")
                .with_label(message.clone()),
        );
    }
    for warning in &status.warnings {
        card = card.child(view.banner_simple(Tone::Warning, warning, None));
    }
    let save_error = view.state.features.settings.transfer.save_error.as_deref();
    if let Some(error) = save_error {
        let message = format!("Couldn't save the new hub on this computer: {error}");
        card = card.child(
            view.error(&message)
                .with_test_id("hub-transfer-save-error")
                .with_label(message.clone()),
        );
    }
    let mut actions = row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(fill(0.0));
    if save_error.is_some() {
        actions = actions.child(view.card_button(
            "hub-transfer-save",
            "Try again",
            ButtonVariant::Primary,
            Some(IconKind::Refresh),
            custom(ACTION_TRANSFER_SAVE),
        ));
    } else if matches!(
        status.state,
        TransferState::Done | TransferState::RolledBack
    ) {
        actions = actions.child(view.card_button(
            "hub-transfer-dismiss",
            "Dismiss",
            ButtonVariant::Secondary,
            None,
            custom(ACTION_TRANSFER_DISMISS),
        ));
    }
    if view.state.connection.is_demo() {
        actions = actions.child(
            view.card_button(
                "hub-transfer-demo-next",
                "Next demo state",
                ButtonVariant::Ghost,
                None,
                custom(ACTION_TRANSFER_DEMO_NEXT),
            )
            .with_style(LayoutStyle::row().shrink(0.0)),
        );
    }
    card.child(actions)
}

pub(crate) fn confirm_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let report = match &ctx.state.features.settings.transfer.phase {
        TransferPhase::Checked(report) if report.passed() && ctx.state.settings_open => Some(report),
        _ => None,
    };
    dialog_modal(
        ctx,
        DialogSpec {
            id: CONFIRM_MODAL,
            open: report.is_some(),
            dismiss: Some(custom(ACTION_TRANSFER_CANCEL)),
            autofocus: None,
            top_anchored: false,
        },
        || confirm_card(ctx, report),
    )
}

fn confirm_card(ctx: &RenderCtx<'_>, report: Option<&TransferReport>) -> Element {
    let tokens = ctx.tokens;
    let card = Element::column(Role::Dialog)
        .with_label("Transfer the hub")
        .with_style(LayoutStyle::column().w(460.0).max_w_full().p(20.0).gap(10.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0);
    let Some(report) = report else {
        return card;
    };
    let target = &report.target;
    let mut card = card.child(
        label(
            format!("Transfer the hub to {target}?"),
            15.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        )
        .ellipsis(),
    );
    let happens = [
        "Autopilot and new threads pause.".to_string(),
        "Both machines are backed up.".to_string(),
        format!("The database, settings and keys are copied to {target}."),
        format!("Workers move to {target}."),
        "This computer becomes a member.".to_string(),
        format!("Unfinished threads on workers are handed to {target}."),
        "Phones pair again, at a new address on port 8443.".to_string(),
    ];
    for (index, text) in happens.iter().enumerate() {
        card = card.child(
            paragraph(format!("• {text}"), 12.0, tokens.text_primary, 1.45)
                .with_test_id(format!("hub-transfer-will-{index}"))
                .with_label(text.clone()),
        );
    }
    card = card.children(warnings(tokens, report));
    let footer = |id: &str, text: &str, variant, action: &str| {
        button(
            id,
            text,
            variant,
            None,
            custom(action),
            ctx.is_hovered(id),
            ctx.is_focused(id),
            tokens,
        )
    };
    card.child(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .justify(Justify::End)
                    .wrapping()
                    .min_w(0.0),
            )
            .child(footer(
                "hub-transfer-cancel",
                "Cancel",
                ButtonVariant::Secondary,
                ACTION_TRANSFER_CANCEL,
            ))
            .child(footer(
                "hub-transfer-start",
                "Transfer hub",
                ButtonVariant::Primary,
                ACTION_TRANSFER_CONFIRM,
            )),
    )
}

#[cfg(test)]
mod tests {
    use crate::render_view;
    use roger_core::{AccentName, SettingsSection, Size, ThemeMode, UiAction, ViewMode};
    use roger_protocol::{
        TransferCheck, TransferProblem, TransferReport, TransferState, TransferStatus,
        TransferStep, TransferStepName, TransferStepState, WorkerNodeView,
    };
    use roger_state::features::settings::{ACTION_TRANSFER_CHECK, ACTION_TRANSFER_CONFIRM};
    use roger_state::{AppState, ConnectionStatus, HubEvent};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    fn state() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state
            .features
            .settings
            .draft
            .expanded_workers
            .insert(super::super::workers::HUB_EXPAND_ID.into());
        state.workers = ["Linux Box", "Mac mini"]
            .into_iter()
            .map(|name| WorkerNodeView {
                id: name.to_string(),
                name: name.to_string(),
                enabled: true,
                ..WorkerNodeView::default()
            })
            .collect();
        state
    }

    fn nodes(state: &AppState) -> Vec<(String, String, bool)> {
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let frame = render_view(
            state,
            &tokens,
            Size::new(1280.0, 4000.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &FontEngine::new(),
        );
        frame
            .ui_tree
            .nodes
            .iter()
            .filter_map(|node| {
                Some((node.test_id.clone()?, node.label.clone(), node.disabled))
            })
            .collect()
    }

    fn find(state: &AppState, id: &str) -> Option<(String, bool)> {
        nodes(state)
            .into_iter()
            .find(|node| node.0 == id)
            .map(|node| (node.1, node.2))
    }

    fn status(state: TransferState) -> HubEvent {
        HubEvent::TransferStatusLoaded {
            status: TransferStatus {
                id: "t-1".into(),
                target: "Mac mini".into(),
                state,
                steps: vec![TransferStep {
                    name: TransferStepName::Copy,
                    state: TransferStepState::Running,
                    detail: Some("Copying".into()),
                }],
                failure: (state != TransferState::Running && state != TransferState::Done).then(
                    || TransferProblem {
                        step: TransferStepName::Start,
                        what: "It did not start.".into(),
                        fix: "Free the port.".into(),
                    },
                ),
                ..TransferStatus::default()
            },
        }
    }

    #[test]
    fn the_button_names_the_mini_and_needs_a_worker_and_no_hub() {
        let mut state = state();
        assert_eq!(
            find(&state, "hub-transfer"),
            Some(("Transfer hub to Mac mini".into(), false))
        );
        state.features.settings.hub.connected = true;
        state.this_machine.hub = false;
        state.this_machine.role = roger_protocol::MachineRole::Member;
        assert_eq!(find(&state, "hub-transfer"), None);
        state.features.settings.hub.connected = false;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.workers.clear();
        assert_eq!(find(&state, "hub-transfer"), None);
    }

    #[test]
    fn a_failed_check_lists_fixes_and_a_passed_one_asks_to_confirm() {
        let mut state = state();
        let report = |ok| HubEvent::TransferChecked {
            node_id: "Mac mini".into(),
            result: Ok(TransferReport {
                node_id: "Mac mini".into(),
                target: "Mac mini".into(),
                checks: vec![TransferCheck {
                    name: "Disk space".into(),
                    ok,
                    detail: "1 GB free.".into(),
                    fix: Some("Free some space.".into()),
                }],
                warnings: vec!["One thread is unfinished.".into()],
            }),
        };

        state.apply_action(UiAction::Custom(ACTION_TRANSFER_CHECK.into()));
        assert_eq!(find(&state, "hub-transfer"), Some(("Checking…".into(), true)));
        state.apply_hub_event(report(false));
        let failed = find(&state, "hub-transfer-check-0").expect("the failing check");
        assert_eq!(failed.0, "Disk space: 1 GB free. Fix: Free some space.");
        assert!(find(&state, "hub-transfer-unchanged").is_some());
        assert!(find(&state, "hub-transfer-retry").is_some());
        assert_eq!(find(&state, "hub-transfer-start"), None);

        state.apply_action(UiAction::Custom(ACTION_TRANSFER_CHECK.into()));
        state.apply_hub_event(report(true));
        assert!(find(&state, "hub-transfer-will-6").is_some());
        assert!(find(&state, "hub-transfer-warning-0").is_some());
        assert!(find(&state, "hub-transfer-start").is_some());

        state.apply_action(UiAction::Custom(ACTION_TRANSFER_CONFIRM.into()));
        assert!(find(&state, "hub-transfer-starting").is_some());
    }

    #[test]
    fn each_state_says_what_is_happening_and_locks_controls_until_it_ends() {
        for (transfer, headline, locked) in [
            (TransferState::Running, "Moving the hub to Mac mini…", true),
            (TransferState::RollingBack, "Undoing the transfer…", true),
            (
                TransferState::WaitingToUndo,
                "Waiting for Mac mini to undo the transfer. Workers stay off on this computer until then. To stop its hub by hand, run `roger-backend hub uninstall` on it; the undo finishes once this computer reaches it.",
                true,
            ),
            (TransferState::RolledBack, "Your old setup is back.", false),
            (TransferState::Done, "Mac mini is the hub now.", false),
        ] {
            let mut state = state();
            state
                .features
                .settings
                .draft
                .expanded_workers
                .insert("Mac mini".into());
            state.apply_hub_event(status(transfer));
            assert_eq!(find(&state, "hub-transfer-state").unwrap().0, headline);
            assert_eq!(find(&state, "hub-transfer-step-4").unwrap().0, "Copy: running");
            assert_eq!(find(&state, "hub-transfer-step-6").unwrap().0, "Connect: waiting");
            for id in ["hub-connect", "worker-pair", "worker-drain-Mac mini"] {
                let disabled = find(&state, id).expect(id).1;
                // why: Connect and pairing may still be off for reasons of their own.
                if id == "worker-drain-Mac mini" || locked {
                    assert_eq!(disabled, locked, "{id} in {transfer:?}");
                }
            }
            assert_eq!(find(&state, "hub-transfer-dismiss").is_some(), !locked);
            assert_eq!(
                find(&state, "hub-transfer").is_some(),
                transfer == TransferState::RolledBack
            );
        }
    }
}
