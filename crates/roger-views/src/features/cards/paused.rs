use super::card_header::{card_header, CardHeader};
use super::controls::thread_controls;
use super::shell::{body, footer, markdown, CardButton};
use super::progress::progress;
use super::steps::steps;
use super::thread::status_ink;
use crate::features::composer::{composer, Composer};
use crate::features::inspector::followup::queued_tray;
use crate::main_view::RenderCtx;
use roger_core::{DockAction, Edges, IconKind, Role};
use roger_kit::{divider, modal, ButtonVariant};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::TaskCommand;
use roger_state::features::composer::composer_field;
use roger_state::logic::threads::thread_status::describe_thread_status;

const PAUSED_MODAL: &str = "paused-card";
const PANEL_WIDTH: f32 = 560.0;

pub(crate) fn build_paused_card(ctx: &RenderCtx<'_>) -> Option<Element> {
    let task = ctx.state.paused_card_task()?;
    let tokens = ctx.tokens;
    let id = task.id.as_str();
    let status = describe_thread_status(task);
    let ink = status_ink(ctx, status.tone);

    modal(
        ctx.ui,
        PAUSED_MODAL,
        true,
        Some(DockAction::ClosePaused.into()),
        || {
            let close = CardButton::new("paused-close", "Close", DockAction::ClosePaused)
                .variant(ButtonVariant::Ghost)
                .icon(IconKind::X)
                .build(ctx);
            let head = card_header(
                ctx,
                CardHeader {
                    id,
                    prefix: "paused-",
                    task: Some(task),
                    title: &task.title,
                    status: status.label,
                    ink,
                    icon: None,
                    extras: Vec::new(),
                    controls: Vec::new(),
                    close: Some(close),
                    position: None,
                    width: PANEL_WIDTH - 46.0,
                    machine: true,
                },
            );

            let summary = Some(task.latest_summary.trim())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| task.goal.trim());
            let mut content = body(ctx, &format!("paused-body-{id}"));
            if !summary.is_empty() {
                content = content.child(markdown(
                    ctx,
                    &format!("paused-summary:{id}"),
                    summary,
                    Some(id),
                ));
            }

            content = content
                .children(thread_controls(ctx, task, |_| true))
                .children(progress(ctx, task))
        .child(steps(ctx, task))
                .children((!task.queued_messages.is_empty()).then(|| queued_tray(ctx, task)));

            let field = composer_field(id);
            let input = composer(
                ctx,
                &Composer {
                    field: &field,
                    draft: id,
                    value: ctx.state.field_text(&field),
                    placeholder: "Send something into this thread…",
                    lines: 1..=6,
                    submit: DockAction::SendFromCard(id.to_string()).into(),
                    send_label: "Send to thread",
                    stop: None,
                    catch_all: false,
                },
            )
            .with_label(format!("Send to {}", task.title));

            let resuming = ctx.state.is_loading(TaskCommand::Resume {
                task_id: id.to_string(),
                prompt: None,
            });
            let cancelling = ctx.state.is_loading(TaskCommand::Cancel {
                task_id: id.to_string(),
            });
            let actions = footer(
                vec![CardButton::new(
                    "paused-cancel",
                    if cancelling { "Cancelling…" } else { "Cancel thread" },
                    DockAction::Cancel(id.to_string()),
                )
                .variant(ButtonVariant::Ghost)
                .icon(IconKind::Stop)
                .enabled(!cancelling)
                .build(ctx)],
                vec![CardButton::new(
                    "paused-resume",
                    if resuming { "Resuming…" } else { "Resume" },
                    DockAction::Resume(id.to_string()),
                )
                .variant(ButtonVariant::Primary)
                .icon(IconKind::Play)
                .enabled(!resuming)
                .build(ctx)],
            );

            let mut style = LayoutStyle::column().w_full().max_w(PANEL_WIDTH).min_h(0.0).clip();
            style.max_height = roger_layout::Dim::Percent(100.0);
            Element::column(Role::Region)
                .with_test_id("paused-card-panel")
                .with_label(task.title.clone())
                .with_style(style)
                .with_background(tokens.bg_surface)
                .with_border(roger_core::Border::new(1.0, tokens.border_medium))
                .with_radius(tokens.radius_lg)
                .child(head)
                .child(divider(tokens))
                .child(content)
                .child(
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .w_full()
                                .shrink(0.0)
                                .padding(Edges::xy(14.0, 10.0)),
                        )
                        .child(input),
                )
                .child(divider(tokens))
                .child(actions)
        },
    )
}
