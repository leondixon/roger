use super::shell::prose;
use super::thread::status_ink;
use crate::features::dock::live_spinner;
use crate::features::widgets::text_line;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, CursorKind, Edges, FontKind, FontWeight, IconKind, Role, Selectable, TextAlign,
    TextSpan, TextStyle, UiAction, RichText,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

pub(super) fn status_line(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let tokens = ctx.tokens;
    let status = ctx.state.live_status(task)?;
    let mut text = strip_status_refs(&status.text).into_owned();
    if let Some(quiet) = ctx.state.live_quiet_label(task) {
        text = format!("{text} · {quiet}");
    }
    let ink = status_ink(ctx, status.tone);
    let mark = if status.working {
        live_spinner(ctx, 12.0, ink)
    } else {
        Element::icon(IconKind::Clock, ink, 13.0)
    };
    let mut words = prose(text.clone(), 13.0, FontWeight::Medium, tokens.text_primary)
        .max_lines(2)
        .with_tooltip(text.clone())
        .with_selectable(Selectable {
            key: format!("thread-live:{}", task.id),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        });
    words.style.flex_grow = 1.0;
    Some(
        Element::row(Role::Status)
            .with_test_id("card-live-status")
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Start)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::new(3.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(mark),
            )
            .child(words),
    )
}

pub(super) fn parent_line(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let parent = ctx.state.task_by_id(task.parent_task_id.as_deref()?)?;
    let tokens = ctx.tokens;
    let id = "card-parent";
    let link_style = TextStyle {
        font: FontKind::Sans,
        size: tokens.size_xs,
        weight: FontWeight::Regular,
        line_height: 1.35,
        color: if ctx.is_hovered(id) {
            tokens.text_strong
        } else {
            tokens.text_primary
        },
        align: TextAlign::Left,
        wrap: false,
    };
    let mut span = TextSpan::new(parent.title.clone(), &link_style);
    span.underline = true;
    let link = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(parent.title.clone())
        .with_style(
            LayoutStyle::row()
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0)
                .align(Align::Center),
        )
        .with_action(UiAction::OpenThreadCard(parent.id.clone()))
        .with_focusable(true)
        .with_focused(ctx.is_focused(id))
        .with_cursor(CursorKind::Pointer)
        .child(Element::rich_text(RichText::new(&link_style, vec![span])).ellipsis());
    let runs_on = ctx.state.runs_on(task).map(|machine| {
        text_line(
            format!("· runs on {machine}"),
            tokens.size_sm,
            tokens.text_secondary,
        )
        .ellipsis()
    });
    let row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(4.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(text_line("Sub-thread of", tokens.size_xs, tokens.text_muted))
        .child(link)
        .children(runs_on);
    Some(row)
}
