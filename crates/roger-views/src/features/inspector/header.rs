use crate::features::widgets::{icon_button, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    DiffAction, Edges, FontWeight, IconKind, InspectorAction, InspectorTab, ResolvedTokens, Role,
    ScrollAxis, UiAction, UiCommand,
};
use roger_kit::{scroll_area, scroll_axis, badge, label, menu, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Dim, Element, LayoutStyle, Placement};
use roger_protocol::{OrchTask, OrchTaskStatus, StatusRefTone};
use roger_state::AppState;
use roger_state::logic::plan::deck_cards::TicketPrefixes;
use roger_state::logic::threads::assignments::{
    assigned_issue_key, internal_ticket_id, is_auto_fix_task,
};
use roger_state::logic::threads::artifacts::group_artifact_versions;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::logic::threads::threads_hud::{
    describe_task_loop_badge, is_compute_paused_task, LoopBadgeTone,
};

const SWITCHER: &str = "insp-switcher";
const SWITCHER_ANCHOR: &str = "inspector-thread-switcher";

pub fn build(ctx: &RenderCtx<'_>, task: Option<&OrchTask>) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Region)
        .with_test_id("inspector-header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(46.0)
                .shrink(0.0)
                .px(12.0)
                .gap(8.0)
                .align(Align::Center),
        );
    if let Some(task) = task {
        row = row
            .child(identity(ctx, task))
            .child(tabs(ctx, task))
            .child(actions(ctx, task));
    } else if let Some(file) = &ctx.state.features.inspector.open_file {
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        row = row
            .child(
                label(
                    clip_title(name),
                    tokens.size_base,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .with_test_id("inspector-title")
                .with_tooltip(file.path.clone()),
            )
            .child(roger_kit::spacer());
    } else {
        row = row.child(roger_kit::spacer());
    }
    row.child(icon_button(
        ctx,
        "inspector-close",
        "Close (Esc)",
        IconKind::X,
        UiAction::CloseInspector,
    ))
    .with_background(tokens.bg_chat)
}

fn identity(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let title = if task.title.is_empty() {
        "Thread"
    } else {
        &task.title
    };
    let title = &match state.features.inspector.runs.get(&task.id) {
        Some(run) if state.inspector_tab == InspectorTab::Run => {
            format!("Run to test · {}", run.label)
        }
        _ => title.to_string(),
    };
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Center)
            .shrink(1.0)
            .min_w(0.0)
            .max_w(340.0)
            .clip(),
    );

    let switchable = state.tasks.len() > 1;
    let mut name = if switchable {
        small_button(
            ctx,
            SWITCHER_ANCHOR,
            title.as_str(),
            ButtonVariant::Ghost,
            None,
            UiAction::Ui(UiCommand::TogglePopover {
                id: SWITCHER.into(),
                anchor: roger_core::AnchorTo::Node(SWITCHER_ANCHOR.into()),
            }),
        )
        .with_label("Switch thread")
        .with_value(title)
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0))
    } else {
        label(
            title.as_str(),
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        )
        .with_test_id("inspector-title")
        .ellipsis()
    };
    name.style.flex_shrink = 1.0;
    name.style.min_width = Dim::Px(0.0);
    name.children = name.children.into_iter().map(Element::ellipsis).collect();
    row = row.child(name);

    if is_auto_fix_task(task) {
        row = row.child(badge("Auto-fix", Tone::Accent, tokens));
    }
    let prefixes: TicketPrefixes = state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    let key = assigned_issue_key(task)
        .map(str::to_string)
        .or_else(|| internal_ticket_id(task, &prefixes));
    if let Some(key) = key {
        row = row.child(
            badge(key, Tone::Muted, tokens).with_test_id("inspector-ticket-key"),
        );
    }
    for source in &task.source_task_ids {
        let id = format!("inspector-source-chip-{source}");
        row = row.child(small_button(
            ctx,
            &id,
            format!("From {}", state.format_source_thread_ref(source)),
            ButtonVariant::Secondary,
            None,
            UiAction::OpenInspector {
                task_id: source.clone(),
                tab: InspectorTab::Activity,
            },
        ));
    }
    row
}

fn clip_title(title: &str) -> String {
    const MAX: usize = 34;
    match title.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_string(),
    }
}

pub fn switcher_menu(ctx: &RenderCtx<'_>, current: &OrchTask) -> Option<Element> {
    let items = ctx
        .state
        .tasks
        .iter()
        .map(|task| {
            let prefix = if task.parent_task_id.is_some() {
                "↳ "
            } else {
                ""
            };
            MenuItem::new(
                format!("insp-switch-{}", task.id),
                format!("{prefix}{}", clip_title(&task.title)),
                UiAction::OpenInspector {
                    task_id: task.id.clone(),
                    tab: InspectorTab::Activity,
                },
            )
            .checked(task.id == current.id)
        })
        .collect();
    menu(
        ctx.ui,
        SWITCHER,
        Placement::default(),
        items,
        ctx.tokens,
    )
}

fn shows_diff_stats(state: &AppState) -> bool {
    state.features.inspector.open_file.is_none() && state.inspector_tab == InspectorTab::Diff
}

fn tabs(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let area = scroll_area(ctx.ui, "inspector-tabs", tokens);
    let mut style = LayoutStyle::row()
        .grow(1.0)
        .min_w(96.0)
        .gap(4.0)
        .padding(Edges::xy(0.0, 5.0))
        .align(Align::Center)
        .clip();
    if !shows_diff_stats(state) {
        style = style.w(0.0);
    }
    let mut list = scroll_axis(area, ScrollAxis::Horizontal)
        .with_role(Role::TabList)
        .with_label("Thread views and artifacts")
        .with_style(style)
        .arrow_navigation(true);

    let view = |tab: InspectorTab, test_id: &str, text: &str| {
        tab_button(
            ctx,
            test_id,
            text,
            state.inspector_tab == tab && state.features.inspector.open_file.is_none(),
            UiAction::SelectInspectorTab(tab),
            tokens,
        )
    };

    list = list.child(view(InspectorTab::Activity, "inspector-tab-activity", "Activity"));

    let open = state.features.artifacts.open.as_deref();
    let artifacts = state.artifacts.iter().filter(|a| a.task_id == task.id);
    for group in group_artifact_versions(artifacts) {
        let selected = state.inspector_tab == InspectorTab::Artifacts
            && state.features.inspector.open_file.is_none()
            && group.versions.iter().any(|a| Some(a.id.as_str()) == open);
        let title = if group.latest.title.is_empty() {
            &group.latest.kind
        } else {
            &group.latest.title
        };
        list = list.child(tab_button(
            ctx,
            &format!("inspector-artifact-tab-{}", group.latest.id),
            &clip_title(title),
            selected,
            InspectorAction::ShowArtifact(group.latest.id.clone()).into(),
            tokens,
        ));
    }

    if task.project_id.is_some() && !task.is_repoless() || task.worktree_path.is_some() {
        list = list
            .child(view(InspectorTab::Diff, "inspector-tab-diff", "Diff"))
            .child(view(InspectorTab::Impact, "inspector-tab-impact", "Impact"))
            .child(view(
                InspectorTab::ReviewGuide,
                "inspector-tab-guide",
                "Review guide",
            ));
    }
    if state.features.inspector.runs.contains_key(&task.id) {
        list = list.child(view(InspectorTab::Run, "inspector-tab-run", "Run"));
    }
    list
}

fn tab_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    selected: bool,
    action: UiAction,
    tokens: &ResolvedTokens,
) -> Element {
    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_selected(selected)
        .with_focusable(true)
        .with_focused(ctx.is_focused(test_id))
        .with_cursor(roger_core::CursorKind::Pointer)
        .child(label(
            text,
            tokens.size_sm,
            if selected {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            if selected {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ));
    if selected {
        el = el.with_background(tokens.bg_surface_active);
    } else if ctx.is_hovered(test_id) {
        el = el.with_background(tokens.bg_surface_hover);
    }
    el
}

fn actions(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(6.0)
            .shrink(0.0)
            .align(Align::Center)
            .padding(Edges::default()),
    );
    // why: long branch and change counts give up their room before the view tabs do.
    if shows_diff_stats(state) {
        row.style.flex_shrink = 1000.0;
        row.style.min_width = Dim::Px(0.0);
    }

    let tab = state.features.inspector.open_file.is_none();
    let tab = tab.then_some(state.inspector_tab);
    if tab == Some(InspectorTab::Activity) {
        let (text, tone) = status_badge(task);
        row = row
            .child(badge(text, tone, tokens).with_test_id("inspector-status"))
            .child(icon_button(
                ctx,
                "inspector-refresh-activity",
                "Refresh activity summary",
                IconKind::Refresh,
                InspectorAction::RefreshActivity(task.id.clone()).into(),
            ));
    }

    if tab == Some(InspectorTab::Impact) {
        row = row.child(icon_button(
            ctx,
            "inspector-refresh-impact",
            "Refresh change impact",
            IconKind::Refresh,
            DiffAction::Refresh(task.id.clone()).into(),
        ));
    }

    if tab == Some(InspectorTab::Diff) {
        row = row.children(crate::features::diff::header_actions(ctx, task));
    }

    row = row.children(crate::features::artifacts::rail_toggle(ctx, task));
    if tab == Some(InspectorTab::Artifacts) {
        row = row.children(crate::features::artifacts::header_actions(ctx, task));
    }

    if state.can_action_in_repo(task) {
        row = row.child(small_button(
            ctx,
            "inspector-action-in-repo-btn",
            "Action in repo…",
            ButtonVariant::Secondary,
            None,
            UiAction::ToggleActionInRepoMenu,
        ));
    }

    if let Some(loop_badge) = describe_task_loop_badge(task) {
        let tone = match loop_badge.tone {
            LoopBadgeTone::Success => Tone::Success,
            LoopBadgeTone::Warning => Tone::Warning,
            LoopBadgeTone::Danger => Tone::Danger,
            LoopBadgeTone::Accent => Tone::Accent,
            LoopBadgeTone::Neutral => Tone::Muted,
        };
        row = row.child(
            badge(loop_badge.label.clone(), tone, tokens)
                .with_test_id("inspector-loop-badge")
                .with_tooltip(loop_badge.detail.clone()),
        );
    }

    let ended = matches!(
        task.status,
        OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
    ) || task.merged_at.is_some();
    if !ended {
        let autonomous = state.is_autonomous(&task.id);
        row = row.child(
            roger_kit::mode_toggle(
                "inspector-autonomy",
                state.autonomy_tag(&task.id),
                autonomous,
                UiAction::ToggleCardAutonomy(task.id.clone()),
                ctx.is_hovered("inspector-autonomy"),
                tokens,
            )
            .with_checked(Some(autonomous)),
        );
    }
    row
}

fn status_badge(task: &OrchTask) -> (String, Tone) {
    if is_compute_paused_task(task) {
        return ("Paused · Compute".to_string(), Tone::Warning);
    }
    let status = describe_thread_status(task);
    let tone = match status.tone {
        StatusRefTone::Live => Tone::Accent,
        StatusRefTone::Warn => Tone::Warning,
        StatusRefTone::Done => Tone::Success,
        StatusRefTone::Fail => Tone::Danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => Tone::Muted,
    };
    (status.label.to_string(), tone)
}
