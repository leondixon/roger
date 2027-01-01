use super::head::{badge_item};
use super::card_header::{card_header, CardHeader};
use super::shell::{body, footer, prose, row, runnable_markdown, CardButton};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, Color, CursorKind, Edges, FontWeight, IconKind, MachineRunAction, Role,
    UiAction,
};
use roger_kit::{badge, divider, label, spacer, ButtonVariant, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{MachineRun, MachineRunPhase, MachineRunTarget, OrchTask};
use roger_state::features::cards::machine_run::count_machines;
use roger_state::logic::threads::subthreads::{
    subthread_state, subthread_state_label, SubthreadState,
};
use roger_state::DeckCard;

pub fn build_machine_run_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let Some(task) = ctx.state.task_by_id(&card.task_id) else {
        return base;
    };
    let Some(run) = task.machine_run.as_ref() else {
        return base;
    };
    let confirming = run.phase == MachineRunPhase::Confirming;
    let working = ctx.state.machines_working(run);
    let started = run.machines.iter().filter(|m| m.task_id.is_some()).count();
    let progress = if confirming {
        "Confirm".to_string()
    } else {
        format!("{} of {} done", started - working.min(started), started)
    };
    let mut content = body(ctx, &format!("machine-run-body-{}", task.id))
        .child(
            prose(
                if confirming {
                    "Each machine you tick gets its own thread, and the results come back here."
                } else {
                    "Each machine works in its own thread."
                },
                12.0,
                FontWeight::Regular,
                ctx.tokens.text_secondary,
            )
            .with_test_id("machine-run-note"),
        );
    if confirming {
        content = content
            .child(section_title(ctx, "What each machine is told"))
            .child(
                runnable_markdown(
                    ctx,
                    &format!("machine-run-prompt-{}", task.id),
                    &run.prompt,
                    Some(&task.id),
                )
                .with_test_id("machine-run-prompt"),
            );
    }
    let mut list = Element::column(Role::List)
        .with_label("Machines")
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .with_border(Border::new(1.0, ctx.tokens.border_subtle))
        .with_radius(ctx.tokens.radius_sm);
    for (at, target) in run.machines.iter().enumerate() {
        if at > 0 {
            list = list.child(divider(ctx.tokens));
        }
        list = list.child(if confirming {
            pick_row(ctx, task, target)
        } else {
            result_row(ctx, task, target)
        });
    }
    content = content.child(section_title(ctx, "Machines")).child(list);
    base.child({
        let mut header = CardHeader::new(
            ctx,
            card,
            "Every machine",
            ctx.tokens.accent_text,
            (index, total),
        );
        let mut item = badge_item(&progress, Tone::Neutral, ctx.tokens);
        item.element = item.element.with_test_id("machine-run-progress");
        header.extras.push(item);
        card_header(ctx, header)
    })
    .child(divider(ctx.tokens))
    .child(content)
    .child(divider(ctx.tokens))
    .child(actions(ctx, task, run, working))
}

fn action(task: &OrchTask, action: MachineRunAction) -> UiAction {
    CardsAction::MachineRun {
        task_id: task.id.clone(),
        action,
    }
    .into()
}

fn section_title(ctx: &RenderCtx<'_>, title: &str) -> Element {
    label(title, 11.0, FontWeight::SemiBold, ctx.tokens.text_muted)
}

fn actions(ctx: &RenderCtx<'_>, task: &OrchTask, run: &MachineRun, working: usize) -> Element {
    let state = ctx.state;
    let leaving = state.machine_run_leaving(&task.id);
    if run.phase == MachineRunPhase::Confirming {
        let picks = state.machine_run_picks(&task.id).len();
        let starting = state.machine_run_starting(&task.id);
        let text = if starting {
            "Starting…".to_string()
        } else {
            format!("Run on {}", count_machines(picks))
        };
        return footer(
            vec![CardButton::new(
                "machine-run-cancel",
                "Cancel",
                action(task, MachineRunAction::Cancel),
            )
            .variant(ButtonVariant::Ghost)
            .enabled(!starting && !leaving)
            .build(ctx)],
            vec![CardButton::new(
                "machine-run-start",
                text,
                action(task, MachineRunAction::Start),
            )
            .variant(ButtonVariant::Primary)
            .enabled(picks > 0 && !starting && !leaving)
            .build(ctx)],
        );
    }
    if working > 0 && state.machine_run_confirming_close(&task.id) {
        let question = format!("Stop {} still working and close?", count_machines(working));
        return footer(
            vec![prose(
                question,
                12.0,
                FontWeight::Medium,
                ctx.tokens.text_primary,
            )
            .with_test_id("machine-run-close-question")],
            vec![
                CardButton::new(
                    "machine-run-keep",
                    "Keep running",
                    action(task, MachineRunAction::ConfirmClose(false)),
                )
                .variant(ButtonVariant::Ghost)
                .build(ctx),
                CardButton::new(
                    "machine-run-close-anyway",
                    "Stop and close",
                    action(task, MachineRunAction::Close),
                )
                .variant(ButtonVariant::Danger)
                .enabled(!leaving)
                .build(ctx),
            ],
        );
    }
    let variant = if working > 0 {
        ButtonVariant::Ghost
    } else {
        ButtonVariant::Primary
    };
    footer(
        Vec::new(),
        vec![CardButton::new(
            "machine-run-close",
            if leaving { "Closing…" } else { "Close" },
            action(task, MachineRunAction::Close),
        )
        .variant(variant)
        .enabled(!leaving)
        .build(ctx)],
    )
}

fn machine_row(id: String, described: String) -> Element {
    let mut line = row().with_test_id(id).with_label(described);
    line.style = line.style.padding(Edges::xy(12.0, 9.0));
    line
}

fn machine_name(ctx: &RenderCtx<'_>, target: &MachineRunTarget, muted: bool) -> Element {
    let ink = if muted {
        ctx.tokens.text_muted
    } else {
        ctx.tokens.text_strong
    };
    label(target.name.as_str(), 12.5, FontWeight::Medium, ink).ellipsis()
}

fn pick_row(ctx: &RenderCtx<'_>, task: &OrchTask, target: &MachineRunTarget) -> Element {
    let tokens = ctx.tokens;
    let ticked = ctx.state.machine_run_ticked(&task.id, target);
    let id = format!("machine-run-pick-{}", row_key(target));
    let reason = target.not_run.as_deref().unwrap_or("Ready");
    let mut line = machine_row(id.clone(), format!("{}: {reason}", target.name))
        .child(check_mark(ctx, ticked, target.ready))
        .child(machine_name(ctx, target, !target.ready))
        .child(spacer())
        .child(label(
            reason,
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));
    if target.ready {
        line = line
            .with_role(Role::Switch)
            .with_checked(Some(ticked))
            .with_focusable(true)
            .with_focused(ctx.is_focused(&id))
            .with_cursor(CursorKind::Pointer)
            .with_action(action(
                task,
                MachineRunAction::Toggle(target.node_id.clone()),
            ));
        if ctx.is_hovered(&id) || ctx.is_focused(&id) {
            line = line.with_background(tokens.bg_surface_hover);
        }
    }
    line
}

fn row_key(target: &MachineRunTarget) -> &str {
    if target.node_id.is_empty() {
        "unpaired"
    } else {
        &target.node_id
    }
}

fn check_mark(ctx: &RenderCtx<'_>, ticked: bool, enabled: bool) -> Element {
    let tokens = ctx.tokens;
    let mark = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(13.0)
                .h(13.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(3.0);
    if ticked {
        return mark
            .with_background(tokens.accent_color)
            .child(Element::icon(IconKind::Check, tokens.text_on_accent, 9.0));
    }
    let border = if enabled {
        tokens.border_strong
    } else {
        tokens.border_subtle
    };
    mark.with_border(Border::new(1.0, border))
}

fn outcome(ctx: &RenderCtx<'_>, thread: &OrchTask) -> (String, Tone, Option<String>) {
    let has_card = ctx
        .state
        .deck_cards()
        .iter()
        .any(|card| card.ask.is_some() && card.task_ids().any(|id| id == thread.id));
    let (text, tone) = match subthread_state(thread) {
        SubthreadState::Ready => ("Done", Tone::Success),
        SubthreadState::Updating if has_card => ("Needs approval", Tone::Warning),
        SubthreadState::Updating => ("Working", Tone::Accent),
        SubthreadState::Asking => (subthread_state_label(thread, has_card), Tone::Warning),
        SubthreadState::Stopped => ("Stopped", Tone::Muted),
        SubthreadState::Failed => (subthread_state_label(thread, has_card), Tone::Danger),
    };
    let detail = match subthread_state(thread) {
        SubthreadState::Ready => Some(thread.latest_summary.as_str()),
        SubthreadState::Failed => thread.error.as_deref(),
        SubthreadState::Updating => thread
            .queue_reason
            .as_deref()
            .or(thread.current_activity.as_deref()),
        SubthreadState::Asking | SubthreadState::Stopped => None,
    };
    let detail = detail
        .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| line.trim_start_matches(['#', '-', '*', ' ']).to_string());
    (text.to_string(), tone, detail)
}

fn result_row(ctx: &RenderCtx<'_>, task: &OrchTask, target: &MachineRunTarget) -> Element {
    let tokens = ctx.tokens;
    let key = row_key(target);
    let thread = ctx.state.machine_run_thread(target);
    let (status, tone, detail) = match thread {
        Some(thread) => outcome(ctx, thread),
        None if target.task_id.is_some() => ("Working".to_string(), Tone::Accent, None),
        None => (
            "Not run".to_string(),
            Tone::Muted,
            target.not_run.clone().filter(|why| why != "Not run"),
        ),
    };
    let described = match &detail {
        Some(detail) => format!("{}: {status}. {detail}", target.name),
        None => format!("{}: {status}", target.name),
    };
    let mut text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(2.0),
        )
        .child(machine_name(ctx, target, target.task_id.is_none()));
    if let Some(detail) = detail {
        text = text.child(prose(
            detail,
            11.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ));
    }
    let mut line = machine_row(format!("machine-run-row-{key}"), described)
        .child(text)
        .child(badge(status, tone, tokens));
    let again = match thread.map(subthread_state) {
        Some(SubthreadState::Failed | SubthreadState::Stopped) => Some("Retry"),
        None if target.task_id.is_none() && target.ready => Some("Run now"),
        _ => None,
    };
    if let Some(text) = again {
        let id = format!("machine-run-again-{key}");
        let busy = ctx.state.machine_run_busy_on(&task.id, &target.node_id);
        line = line.child(
            CardButton::new(
                &id,
                if busy { "Starting…" } else { text },
                action(task, MachineRunAction::RunOn(target.node_id.clone())),
            )
            .enabled(!busy)
            .build(ctx),
        );
    }
    if let Some(thread) = thread {
        let id = format!("machine-run-open-{key}");
        line = line.child(
            CardButton::new(&id, "Open", UiAction::OpenThreadCard(thread.id.clone()))
                .variant(ButtonVariant::Ghost)
                .build(ctx),
        );
    }
    line.with_background(Color::TRANSPARENT)
}
