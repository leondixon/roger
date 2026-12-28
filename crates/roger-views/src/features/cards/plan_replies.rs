use crate::main_view::RenderCtx;
use roger_core::{DocumentsAction, FontWeight, Role};
use roger_kit::{label, mono_line, paragraph, rich::MarkdownView};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::OrchPlanEdit;

pub(super) fn markdown(ctx: &RenderCtx<'_>, key: String, task_id: &str, text: &str) -> Element {
    plan_markdown(ctx, key, task_id, text, false)
}

pub(super) fn runnable_markdown(
    ctx: &RenderCtx<'_>,
    key: String,
    task_id: &str,
    text: &str,
) -> Element {
    plan_markdown(ctx, key, task_id, text, true)
}

fn plan_markdown(
    ctx: &RenderCtx<'_>,
    key: String,
    task_id: &str,
    text: &str,
    runnable: bool,
) -> Element {
    let worker = super::run_block::worker(ctx, Some(task_id));
    let view = ctx.state.features.documents.view(&key);
    let document = key.clone();
    let task_id = task_id.to_string();
    let events = move |event| {
        Some(
            DocumentsAction::Event {
                document: document.clone(),
                task_id: Some(task_id.clone()),
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let mut rendered = MarkdownView::new(&key);
    if runnable {
        rendered.run = super::run_block::options(ctx, worker.as_ref());
    }
    rendered.events = Some(&events);
    rendered.state = Some(&view);
    rendered.view(text, ctx.tokens)
}

#[expect(dead_code, reason = "shared plan reply helper kept for card views")]
pub(super) fn user_bubble(ctx: &RenderCtx<'_>, text: &str) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_label("Your message")
        .with_style(LayoutStyle::column().w_full().px(10.0).py(8.0).shrink(0.0))
        .with_background(tokens.bg_surface_active)
        .with_radius(8.0)
        .child(paragraph(text, 13.0, tokens.text_primary, 1.45))
}

pub(super) fn edit_blocks(ctx: &RenderCtx<'_>, edits: &[OrchPlanEdit]) -> Vec<Element> {
    let tokens = ctx.tokens;
    let block = |sign: &str, text: &str, color: roger_core::Color| {
        Element::row(Role::Region)
            .with_value(text.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(color.with_alpha(0.1))
            .with_radius(6.0)
            .child(mono_line(sign, 12.0, color))
            .child(paragraph(text, 12.5, tokens.text_primary, 1.45))
    };
    let mut blocks = Vec::new();
    for edit in edits {
        if let Some(heading) = edit.section_heading.as_deref() {
            blocks.push(label(heading, 11.5, FontWeight::Medium, tokens.text_muted));
        }
        if !edit.before.trim().is_empty() {
            blocks.push(block("-", &edit.before, tokens.danger));
        }
        if !edit.after.trim().is_empty() {
            blocks.push(block("+", &edit.after, tokens.success));
        }
    }
    blocks
}
