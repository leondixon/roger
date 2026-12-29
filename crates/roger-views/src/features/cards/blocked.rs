use super::shell::{body, footer, head_with_controls, heading, markdown, prose, row, CardButton};
use crate::features::composer::hover_preview;
use crate::features::status_chips::relations_strip;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    NativeAction, Role, Selectable, TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, label, mode_toggle, ButtonVariant};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{
    OrchTask, OrchTaskBlocker, OrchTaskStatus, StatusRefTone, TaskCommand, UnblockTaskBody,
};
use roger_state::logic::integrations::linear_issue_links::issue_url;
use roger_state::logic::integrations::linear_mentions::linear_context_item;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_state::logic::threads::thread_blocking::{is_linear_blocker, outcome_label};
use roger_state::logic::threads::thread_context::{build_thread_context_item, ThreadContextOptions};
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::DeckCard;

pub fn build_blocked_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let Some(task) = ctx.state.task_by_id(&card.task_id) else {
        return base;
    };
    let id = task.id.as_str();

    let details: Vec<Element> = if let Some(key) = assigned_issue_key(task) {
        vec![crate::features::status_chips::issue_linked_text(
            ctx,
            key,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
            false,
        )
        .with_tooltip(format!("This thread is assigned {key}"))]
    } else if let Some(ticket_id) = internal_ticket_id(task, &ctx.state.ticket_prefixes()) {
        vec![
            Element::text(
                ticket_id,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_tooltip("Internal ticket"),
        ]
    } else {
        Vec::new()
    };
    let settled = task.status == OrchTaskStatus::Cancelled
        || task.merged_at.is_some()
        || task.acknowledged_at.is_some();
    let controls = (!settled).then(|| {
        mode_toggle(
            "card-autonomy-toggle",
            ctx.state.autonomy_tag(id),
            ctx.state.is_autonomous(id),
            UiAction::ToggleCardAutonomy(id.to_string()),
            ctx.is_hovered("card-autonomy-toggle"),
            tokens,
        )
        .with_label(format!("Autonomous mode for {}", task.title))
    });

    let goal = Some(task.goal.trim())
        .filter(|goal| !goal.is_empty())
        .unwrap_or(&task.title);
    let mut blockers: Vec<&OrchTaskBlocker> = task
        .blocked_by
        .iter()
        .filter(|blocker| blocker.outcome.as_deref() != Some("removed"))
        .collect();
    blockers.sort_by_key(|blocker| blocker.outcome.is_some());
    let rule = if blockers.iter().any(|blocker| blocker.is_stuck()) {
        "It will not start by itself. Use Start anyway, or leave it on hold."
    } else if blockers.iter().all(|blocker| blocker.require_merge) {
        "It stays on hold until every thread here is merged."
    } else if blockers.iter().any(|blocker| is_linear_blocker(blocker)) {
        "It stays on hold until every blocker here is settled."
    } else {
        "It stays on hold until every thread here is dealt with."
    };

    let mut waiting = section(ctx, "Waiting for").child(
        prose(rule, 12.5, FontWeight::Regular, tokens.text_secondary).with_selectable(Selectable {
            key: format!("blocked-rule:{id}"),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        }),
    );
    for blocker in blockers {
        waiting = waiting.child(blocker_row(ctx, blocker));
    }

    let mut content = body(ctx, &format!("blocked-body-{id}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(1.0)
                .min_h(0.0)
                .padding(Edges::new(16.0, 22.0, 18.0, 22.0))
                .gap(18.0)
                .clip(),
        )
        .child(
            heading(ctx, &task.title).with_selectable(Selectable {
                key: format!("blocked-title:{id}"),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            }),
        )
        .child(section(ctx, "What this thread will do").child({
            let mut area = roger_kit::scroll_area(ctx.ui, &format!("blocked-goal:{id}"), tokens)
                .child(markdown(ctx, &format!("blocked:{id}"), goal, Some(id)));
            area.style.max_height = roger_layout::Dim::Px(240.0);
            area.style.width = roger_layout::Dim::Percent(100.0);
            area
        }))
        .child(waiting);
    if let Some(note) = task.block_note.as_deref().filter(|note| !note.is_empty()) {
        content = content.child(section(ctx, "Note about waiting").child(markdown(
            ctx,
            &format!("blocked-note:{id}"),
            note,
            Some(id),
        )));
    }

    let activity_open = super::thread::is_card_activity_open(ctx, task);
    if activity_open {
        content = content.child(super::thread::card_activity_section(ctx, task));
    }

    let starting = ctx.state.is_loading(TaskCommand::Unblock {
        task_id: id.to_string(),
        body: UnblockTaskBody::default(),
    });
    let actions = footer(
        vec![CardButton::new(
            "blocked-open-activity",
            if activity_open {
                "Hide activity"
            } else {
                "Open activity"
            },
            super::thread::toggle_card_activity_action(id),
        )
        .variant(ButtonVariant::Ghost)
        .icon(IconKind::Activity)
        .build(ctx)],
        vec![
            CardButton::new(
                "blocked-start-anyway",
                "Start anyway",
                UiAction::StartBlockedThread(id.to_string()),
            )
            .icon(IconKind::Play)
            .enabled(!starting)
            .build(ctx),
            CardButton::new(
                "deck-dismiss",
                "Dismiss",
                UiAction::DismissDeckCard(card.id.clone()),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::X)
            .kbd("⌘2")
            .build(ctx),
        ],
    )
    .with_style(
        LayoutStyle::row()
            .w_full()
            .padding(Edges::new(12.0, 22.0, 14.0, 22.0))
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    )
    .with_background(tokens.bg_chat);

    content.style.flex_grow = 1.0;

    base.child(head_with_controls(
        ctx,
        "Blocked",
        tokens.text_muted,
        details,
        controls,
        (index, total),
    ))
    .children(relations_strip(ctx, task, false))
    .child(divider(tokens))
    .child(content)
    .child(super::thread::card_chat_composer(ctx, task))
    .child(divider(tokens))
    .child(actions)
}

fn section(ctx: &RenderCtx<'_>, title: &str) -> Element {
    Element::column(Role::Region)
        .with_label(title)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(label(
            title,
            11.0,
            FontWeight::SemiBold,
            ctx.tokens.text_muted,
        ))
}

fn blocker_row(ctx: &RenderCtx<'_>, blocker: &OrchTaskBlocker) -> Element {
    let tokens = ctx.tokens;
    let linear = is_linear_blocker(blocker);
    let need = match blocker.outcome.as_deref() {
        Some(outcome) => format!(
            "{}. Nothing left to do.",
            outcome_label(outcome).unwrap_or(outcome)
        ),
        None if blocker.is_stuck() => format!(
            "{} without a merge.",
            blocker
                .ended
                .as_deref()
                .and_then(outcome_label)
                .unwrap_or("Ended")
        ),
        None if blocker.require_merge => "Must be merged.".to_string(),
        None if linear => "Must be completed or canceled in Linear.".to_string(),
        None => "Must be merged, closed, cancelled or discarded.".to_string(),
    };
    row().child(blocker_chip(ctx, blocker)).child(prose(
        need,
        11.5,
        FontWeight::Regular,
        if blocker.is_stuck() {
            tokens.warning
        } else {
            tokens.text_muted
        },
    ))
}

pub(crate) fn blocker_chip(ctx: &RenderCtx<'_>, blocker: &OrchTaskBlocker) -> Element {
    let tokens = ctx.tokens;
    let id = blocker.task_id.as_str();
    let thread: Option<&OrchTask> = ctx.state.task_by_id(id);
    let (name, status, ink, action) = if is_linear_blocker(blocker) {
        let workspace = ctx.state.features.linear.workspace.as_ref();
        let open =
            issue_url(id, workspace).map(|url| UiAction::Native(NativeAction::OpenExternal(url)));
        (id, None, tokens.text_muted, open)
    } else if let Some(task) = thread {
        let status = describe_thread_status(task);
        let ink = tone_ink(ctx, status.tone);
        let open = UiAction::OpenThreadCard(id.to_string());
        (task.title.as_str(), Some(status.label), ink, Some(open))
    } else {
        (blocker.title.as_str(), None, tokens.text_muted, None)
    };

    let test_id = format!("blocker-{id}");
    let item = if is_linear_blocker(blocker) {
        let issue = ctx.state.linear_issue(id);
        issue.map(|issue| linear_context_item(&issue))
    } else {
        thread.map(|task| build_thread_context_item(task, &ThreadContextOptions::default()))
    };
    let card = item.and_then(|item| hover_preview(ctx, &test_id, &item));
    let hovered = action.is_some() && ctx.is_hovered(&test_id);
    let spoken = status.map_or_else(|| name.to_string(), |status| format!("{name}, {status}"));
    let mut name_el = label(name, 12.5, FontWeight::Medium, tokens.text_primary).ellipsis();
    name_el.style.max_width = roger_layout::Dim::Px(190.0);
    let mut chip = Element::row(if action.is_some() {
        Role::Button
    } else {
        Role::Badge
    })
    .with_test_id(test_id)
    .with_label(spoken)
    .with_style(
        LayoutStyle::row()
            .align(Align::Center)
            .gap(5.0)
            .px(7.0)
            .py(1.0)
            .shrink(0.0),
    )
    .with_background(Color::TRANSPARENT)
    .with_border(roger_core::Border::new(
        1.0,
        if hovered {
            tokens.text_muted
        } else {
            tokens.border_medium
        },
    ))
    .with_radius(6.0)
    .child(
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
            .with_background(ink)
            .with_radius(3.0),
    )
    .child(name_el);
    if let Some(status) = status {
        chip = chip.child(label(status, 11.5, FontWeight::Regular, ink));
    }
    if let Some(card) = card {
        chip = chip.child(card);
    }
    match action {
        Some(action) => chip
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer),
        None => chip,
    }
}

fn tone_ink(ctx: &RenderCtx<'_>, tone: StatusRefTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        StatusRefTone::Live | StatusRefTone::Done => tokens.success,
        StatusRefTone::Warn => tokens.warning,
        StatusRefTone::Fail => tokens.danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => tokens.text_muted,
    }
}
