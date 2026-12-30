pub(crate) mod followup;
pub(crate) mod header;
mod impact;
mod run;
pub mod terminal;

use crate::features::artifacts::files;
use crate::features::cards::autofix_link_row;
use crate::features::status_chips::relations_strip;
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{Edges, InspectorTab, Role, SetupStep, UiAction};
use roger_kit::{ButtonVariant, Tone};
use roger_layout::{AbsoluteInset, Element, Justify, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus};
use roger_state::logic::integrations::engine_setup::needs_setup;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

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
            "Specs, mockups, diagrams, screenshots, and diffs appear here.",
            Vec::new(),
        ));
    };

    let in_artifacts =
        file.is_none() && state.inspector_tab == InspectorTab::Artifacts;
    let left_rail = crate::features::artifacts::rail(ctx, task);
    let side_chat = in_artifacts
        .then(|| crate::features::artifacts::side_chat_pane(ctx, task))
        .flatten();
    let narrow_chat = side_chat.is_some() && ctx.viewport.width <= 780.0;

    let mut content_col = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .clip(),
        )
        .children(failure_banner(ctx, task))
        .child(body(ctx, task).selection_region(crate::features::chats::INSPECTOR_PASSAGE));
    if !matches!(state.inspector_tab, InspectorTab::Run | InspectorTab::Artifacts)
        || file.is_some()
    {
        content_col = content_col.child(followup::build(ctx, task));
    }

    let mut main = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .align(roger_layout::Align::Stretch)
            .clip(),
    );
    if !narrow_chat {
        main = main.children(left_rail).child(content_col);
    }
    main = main.children(side_chat);

    root = root.child(main);

    root = root.children(header::switcher_menu(ctx, task));
    root = root.children(header::model_menu(ctx, task));

    if state.action_in_repo_menu_open && state.can_action_in_repo(task) {
        root = root.child(crate::overlays::build_action_in_repo_popover(
            ctx,
            &task.id,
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
        InspectorTab::Diff => crate::features::diff::build(ctx, task),
        InspectorTab::ReviewGuide => crate::features::guide::build(ctx, task),
        InspectorTab::Run => run::build(ctx, task),
        InspectorTab::Artifacts => crate::features::artifacts::build(ctx, task),
        InspectorTab::Impact => impact::build(ctx, task),
    }
}

fn failure_banner(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let error = task.error.as_deref().filter(|error| !error.is_empty())?;
    if task.status != OrchTaskStatus::Failed {
        return None;
    }
    let mut actions = Vec::new();
    if needs_setup(error) {
        actions.push(small_button(
            ctx,
            "inspector-open-setup",
            "Open setup",
            ButtonVariant::Primary,
            None,
            UiAction::OpenSetup(SetupStep::default()),
        ));
    }
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .gap(8.0)
                    .padding(Edges::new(10.0, 20.0, 0.0, 20.0)),
            )
            .with_background(ctx.tokens.bg_chat)
            .child(banner(
                ctx,
                "inspector-failure",
                Tone::Danger,
                "Thread failed",
                &strip_status_refs(error),
                actions,
            ))
            .children(task.autofix_link.as_ref().map(|link| {
                autofix_link_row(ctx, "inspector-autofix-link", "inspector-autofix-chip", link)
            })),
    )
}
