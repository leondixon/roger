mod activity;
mod followup;
pub(crate) mod header;
mod impact;
mod run;
pub mod terminal;

use crate::features::artifacts::files;
use crate::features::status_chips::relations_strip;
use crate::main_view::RenderCtx;
use roger_core::{InspectorTab, Role, UiAction};
use roger_layout::{AbsoluteInset, Element, Justify, LayoutStyle};
use roger_protocol::OrchTask;

pub fn build(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let task = state
        .inspector_task_id
        .as_deref()
        .and_then(|id| state.task_by_id(id));
    let file = state.features.inspector.open_file.as_ref();
    let name = match (task, file) {
        (Some(task), _) => format!("Thread inspector: {}", task.title),
        (None, Some(file)) => file.path.clone(),
        (None, None) => "Thread inspector".to_string(),
    };

    let mut root = Element::column(Role::Dialog)
        .with_test_id("thread-inspector")
        .with_label(name)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::fill())
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .on_escape(UiAction::CloseInspector)
        .child(header::build(ctx, task))
        .children(task.and_then(|task| relations_strip(ctx, task, true)))
        .child(roger_kit::divider(tokens));

    let Some(task) = task else {
        if let Some(file) = file {
            return root.child(files::build(ctx, None, file));
        }
        return root.child(crate::features::widgets::empty_state(
            ctx,
            "inspector-empty",
            "Nothing to inspect yet",
            "Specs, mockups, diagrams, screenshots, diffs, and thread activity appear here.",
            Vec::new(),
        ));
    };

    root = root
        .children(activity::failure_banner(ctx, task))
        .child(body(ctx, task).selection_region(crate::features::chats::INSPECTOR_PASSAGE));
    if state.inspector_tab != InspectorTab::Run || file.is_some() {
        root = root.child(followup::build(ctx, task));
    }

    root = root.children(header::switcher_menu(ctx, task));

    if state.action_in_repo_menu_open && state.can_action_in_repo(task) {
        root = root.child(crate::overlays::build_action_in_repo_popover(
            state,
            &task.id,
            tokens,
            ctx.hovered_test_id,
            AbsoluteInset {
                left: None,
                right: Some(14.0),
                top: Some(50.0),
                bottom: None,
            },
            Justify::End,
        ));
    }

    root
}

fn body(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    if let Some(file) = &state.features.inspector.open_file {
        return files::build(ctx, Some(task), file);
    }
    match state.inspector_tab {
        InspectorTab::Activity => activity::build(ctx, task),
        InspectorTab::Diff => crate::features::diff::build(ctx, task),
        InspectorTab::ReviewGuide => crate::features::guide::build(ctx, task),
        InspectorTab::Run => run::build(ctx, task),
        InspectorTab::Artifacts => {
            let shown = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .align(roger_layout::Align::Stretch),
                )
                .children(crate::features::artifacts::rail(ctx, task));
            shown.child(crate::features::artifacts::build(ctx, task))
        }
        InspectorTab::Impact => impact::build(ctx, task),
    }
}
