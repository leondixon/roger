use super::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, ProjectFormAction, Role, Shadow,
    ShellAction, UiAction,
};
use roger_kit::{
    button, discard_bar, divider, guard_close, hstack, label, modal, paragraph, scroll_area,
    spacer, switch_sm, text_field, ButtonVariant, FieldProps,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_state::features::shell::{
    run_field, RunCommandDraft, RunPart, MAX_RUN_COMMANDS, PROJECT_DESCRIPTION, PROJECT_NAME,
    PROJECT_PATH, PROJECT_PREFIX, PROJECT_TEAMS,
};
use roger_state::logic::integrations::colors::{swatch, BOT_SWATCHES};

const MODAL: &str = "project-modal";
const WIDTH: f32 = 520.0;

pub fn project_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let state = ctx.state;
    let form = &state.features.shell.project_form;
    let open = state.features.shell.project_editor.is_some();
    let busy = state.is_saving_project() || state.is_removing_project();
    let close = UiAction::from(ShellAction::CloseProjectEditor);
    // why: Escape backs out of the removal question before it closes the dialog.
    let dismiss = if busy {
        None
    } else if form.confirming_remove {
        Some(act(ProjectFormAction::KeepProject))
    } else {
        Some(guard_close(ctx.ui, MODAL, form.is_dirty(), close))
    };
    modal(ctx.ui, MODAL, open, dismiss, || card(ctx, busy))
}

fn act(action: ProjectFormAction) -> UiAction {
    ShellAction::Project(action).into()
}

fn card(ctx: &RenderCtx<'_>, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let title = if form.editing {
        "Edit Repo Folder"
    } else {
        "Add Repo Folder"
    };
    let mut style = LayoutStyle::column()
        .w(WIDTH)
        .max_w(WIDTH)
        .min_h(0.0)
        .clip();
    style.max_height = Dim::Percent(100.0);
    let close = guard_close(
        ctx.ui,
        MODAL,
        form.is_dirty(),
        ShellAction::CloseProjectEditor.into(),
    );
    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(18.0, 12.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            title,
            tokens.size_md,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(spacer())
        .child(
            icon_button(ctx, "project-close", "Close", IconKind::X, 28.0, close)
                .with_disabled(busy),
        );
    let footer = discard_bar(
        ctx.ui,
        MODAL,
        ShellAction::CloseProjectEditor.into(),
        tokens,
    )
    .unwrap_or_else(|| footer(ctx, busy));
    Element::column(Role::Dialog)
        .with_test_id("project-card")
        .with_label(title)
        .with_style(style)
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tokens.shadow_modal,
        })
        .child(header)
        .child(divider(tokens))
        .child(body(ctx))
        .child(divider(tokens))
        .child(footer)
}

fn body(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let values = &form.values;

    let name = group(ctx, "Name").child(input(ctx, PROJECT_NAME, "Name", &values.name, "my-app"));
    let name_style = LayoutStyle::column()
        .gap(6.0)
        .grow(1.0)
        .shrink(1.0)
        .min_w(0.0);
    let prefix = group(ctx, "Ticket prefix")
        .with_style(LayoutStyle::column().gap(6.0).w(130.0).shrink(0.0))
        .child(input(
            ctx,
            PROJECT_PREFIX,
            "Ticket prefix",
            &values.ticket_prefix,
            "APP",
        ));
    let names = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(10.0).shrink(0.0))
        .child(name.with_style(name_style))
        .child(prefix);

    let browse = act(ProjectFormAction::BrowseFolder);
    let path = group(ctx, "Local Folder Path").child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
            .child(input(
                ctx,
                PROJECT_PATH,
                "Local Folder Path",
                &values.path,
                "/Users/you/Documents/coding/my-app",
            ))
            .child(text_button(
                ctx,
                "project-browse",
                "Browse",
                ButtonVariant::Secondary,
                browse,
            )),
    );

    let mut body = scroll_area(ctx.ui, "project-scroll", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .p(18.0)
                .gap(14.0)
                .min_h(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                .child(names)
                .children(prefix_note(ctx)),
        )
        .child(path)
        .child(group(ctx, "Description (optional)").child(input(
            ctx,
            PROJECT_DESCRIPTION,
            "Description (optional)",
            &values.description,
            "Short note about this repo",
        )))
        .child(group(ctx, "Linear team keys (optional)").child(input(
            ctx,
            PROJECT_TEAMS,
            "Linear team keys (optional)",
            &values.linear_team_keys,
            "ENG, AOE",
        )))
        .child(run_commands(ctx))
        .child(switch_row(
            ctx,
            "project-worktree",
            "Work in isolated worktrees by default",
            "Runs threads in an isolated git worktree so your primary checkout stays untouched. \
             Turn off to edit this repo in place.",
            values.default_use_worktree,
            ProjectFormAction::ToggleWorktree,
        ))
        .child(switch_row(
            ctx,
            "project-auto-push",
            "Sync & push to origin on merge",
            "Fetches and fast-forwards the base branch from origin before merging, then pushes \
             merged commits to origin automatically. Skipped for local-only repos without an \
             origin remote.",
            values.auto_push_on_merge,
            ProjectFormAction::ToggleAutoPush,
        ));
    body = body.child(colours(ctx));
    body
}

fn prefix_note(ctx: &RenderCtx<'_>) -> Option<Element> {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let (text, color, role) = if let Some(error) = state.project_prefix_error_shown() {
        (error, tokens.danger, Role::Alert)
    } else if let Some(key) = state.project_prefix_clash() {
        let text = format!(
            "Matches Linear team key “{key}” — internal tickets could look like Linear issues."
        );
        (text, tokens.warning, Role::Region)
    } else {
        let prefix = &state.features.shell.project_form.values.ticket_prefix;
        if prefix.is_empty() {
            return None;
        }
        (
            format!("Example ticket: {prefix}-42"),
            tokens.text_secondary,
            Role::Region,
        )
    };
    Some(
        Element::row(role)
            .with_test_id("project-prefix-note")
            .with_label(text.clone())
            .with_style(LayoutStyle::row().w_full().shrink(0.0))
            .child(paragraph(text, tokens.size_xs, color, tokens.line_height)),
    )
}

fn group(ctx: &RenderCtx<'_>, title: &str) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(label(
            title,
            tokens.size_sm,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
}

fn input(ctx: &RenderCtx<'_>, id: &str, name: &str, value: &str, placeholder: &str) -> Element {
    let tokens = ctx.tokens;
    let props = FieldProps {
        value: Some(value),
        placeholder,
        size: tokens.size_base,
        on_submit: Some(act(ProjectFormAction::Save)),
        ..FieldProps::default()
    };
    let border = if ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        tokens.border_medium
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::xy(10.0, 7.0))
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(text_field(ctx.ui, id, props, tokens).with_label(name))
}

fn text_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    action: UiAction,
) -> Element {
    button(
        test_id,
        text,
        variant,
        None,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    )
    .with_label(text)
}

fn disabled_unless(element: Element, enabled: bool) -> Element {
    if enabled {
        element
    } else {
        element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
    }
}

fn run_commands(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let runs = &form.values.run_commands;
    let add = disabled_unless(
        text_button(
            ctx,
            "project-add-command",
            "Add command",
            ButtonVariant::Ghost,
            act(ProjectFormAction::AddCommand),
        ),
        runs.len() < MAX_RUN_COMMANDS,
    );
    let header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
        .child(label(
            "Run to test commands (optional)",
            tokens.size_sm,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(add);
    let note = |text: &str| {
        paragraph(
            text,
            tokens.size_xs,
            tokens.text_secondary,
            tokens.line_height,
        )
    };
    let mut list = Element::column(Role::List)
        .with_test_id("project-commands")
        .with_label("Run to test commands")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(header);
    if runs.is_empty() {
        list = list.child(note(
            "Add runnable targets shown on Review Cards. The first command is the default target.",
        ));
    }
    for (index, run) in runs.iter().enumerate() {
        list = list.child(command_card(ctx, index, run));
    }
    if runs.len() >= MAX_RUN_COMMANDS {
        list = list.child(note("Maximum of 8 run commands per repo."));
    }
    list
}

fn command_card(ctx: &RenderCtx<'_>, index: usize, run: &RunCommandDraft) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let key = run.key;
    let mut header = hstack(8.0).child(label(
        "Command",
        tokens.size_xs,
        FontWeight::Medium,
        tokens.text_secondary,
    ));
    if index == 0 && form.values.run_commands.len() > 1 {
        header = header.child(label(
            "Primary",
            tokens.size_2xs,
            FontWeight::SemiBold,
            tokens.accent_text,
        ));
    }
    header = header.child(spacer());
    if index > 0 {
        let (name, tooltip) = if index == 1 {
            ("Make command primary", "Make primary")
        } else {
            ("Move command up", "Move up")
        };
        header = header.child(
            icon_button(
                ctx,
                &format!("project-command-{key}-up"),
                name,
                IconKind::ArrowUp,
                24.0,
                act(ProjectFormAction::PromoteCommand(key)),
            )
            .with_tooltip(tooltip),
        );
    }
    header = header.child(icon_button(
        ctx,
        &format!("project-command-{key}-remove"),
        "Remove command",
        IconKind::X,
        24.0,
        act(ProjectFormAction::RemoveCommand(key)),
    ));

    let placeholder = if index == 0 {
        "cargo run -p aoe-studio"
    } else {
        "bun run dev"
    };
    let field = |part, name: &str, value: &str, placeholder: &str| {
        input(ctx, &run_field(key, part), name, value, placeholder)
    };
    let expanded = form.expanded.contains(&key);
    let options_id = format!("project-command-{key}-options");
    let options = text_button(
        ctx,
        &options_id,
        "Subfolder & URL",
        ButtonVariant::Ghost,
        act(ProjectFormAction::ToggleCommandOptions(key)),
    )
    .with_checked(Some(expanded));

    let mut card = Element::column(Role::ListItem)
        .with_test_id(format!("project-command-{key}"))
        .with_label(format!("Run command {}", index + 1))
        .with_style(LayoutStyle::column().w_full().p(10.0).gap(8.0).shrink(0.0))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(header)
        .child(field(
            RunPart::Command,
            "Command",
            &run.command,
            placeholder,
        ))
        .child(group(ctx, "Label").child(field(
            RunPart::Label,
            "Label",
            &run.label,
            if index == 0 {
                "AoE Studio"
            } else {
                "Web dev server"
            },
        )))
        .child(hstack(0.0).child(options));
    if expanded {
        card = card
            .child(group(ctx, "Subfolder").child(field(
                RunPart::Folder,
                "Subfolder",
                &run.cwd_rel,
                "apps/web",
            )))
            .child(group(ctx, "URL").child(field(
                RunPart::Url,
                "URL",
                &run.url,
                "http://localhost:5173",
            )));
    }
    card
}

fn switch_row(
    ctx: &RenderCtx<'_>,
    id: &str,
    title: &str,
    description: &str,
    on: bool,
    action: ProjectFormAction,
) -> Element {
    let tokens = ctx.tokens;
    let text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .gap(2.0)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0),
        )
        .child(label(
            title,
            tokens.size_base,
            FontWeight::Medium,
            tokens.text_primary,
        ))
        .child(paragraph(
            description,
            tokens.size_xs,
            tokens.text_secondary,
            tokens.line_height,
        ));
    let border = if ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Switch)
        .with_test_id(id)
        .with_label(title)
        .with_checked(Some(on))
        .with_action(act(action))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .p(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.5, border))
        .with_radius(tokens.radius_md)
        .child(text)
        .child(switch_sm(on, tokens))
}

fn colours(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = swatch(&ctx.state.features.shell.project_form.values.color).id;
    let mut row = Element::row(Role::List)
        .with_test_id("project-colors")
        .with_label("Color")
        .arrow_navigation(true)
        .with_style(LayoutStyle::row().w_full().gap(8.0).justify(Justify::Start));
    for option in &BOT_SWATCHES {
        let id = format!("project-color-{}", option.id);
        let checked = option.id == chosen;
        let [_, red, green, blue] = option.color.to_be_bytes();
        let ring = if ctx.is_focused(&id) {
            tokens.focus_ring
        } else if checked {
            tokens.text_strong
        } else {
            tokens.border_subtle
        };
        row = row.child(
            Element::row(Role::Button)
                .with_test_id(id)
                .with_label(option.id)
                .with_checked(Some(checked))
                .with_action(act(ProjectFormAction::SetColor(option.id.to_string())))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(LayoutStyle::row().w(22.0).h(22.0).shrink(0.0))
                .with_background(Color::from_rgba8(red, green, blue, 0xff))
                .with_border(Border::new(2.0, ring))
                .with_radius(11.0),
        );
    }
    group(ctx, "Color").child(row)
}

fn footer(ctx: &RenderCtx<'_>, busy: bool) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let form = &state.features.shell.project_form;
    let row = Element::row(Role::Region)
        .with_test_id("project-footer")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(18.0, 12.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        );
    if form.confirming_remove {
        let question = format!(
            "Removes “{}” from Roger. Files on disk are not touched.",
            state
                .edited_project()
                .map_or(form.values.name.as_str(), |project| project.name.as_str())
        );
        let text = paragraph(
            question.clone(),
            tokens.size_sm,
            tokens.text_primary,
            tokens.line_height,
        );
        let removing = state.is_removing_project();
        return row
            .child(
                Element::row(Role::Alert)
                    .with_test_id("project-remove-question")
                    .with_label(question)
                    .with_style(LayoutStyle::row().grow(1.0).shrink(1.0).min_w(0.0))
                    .child(text),
            )
            .child(disabled_unless(
                text_button(
                    ctx,
                    "project-keep",
                    "Cancel",
                    ButtonVariant::Secondary,
                    act(ProjectFormAction::KeepProject),
                ),
                !busy,
            ))
            .child(disabled_unless(
                text_button(
                    ctx,
                    "project-remove-confirm",
                    if removing {
                        "Removing…"
                    } else {
                        "Remove repo"
                    },
                    ButtonVariant::Danger,
                    act(ProjectFormAction::ConfirmRemove),
                ),
                !busy,
            ));
    }
    let remove = form
        .editing
        .then(|| disabled_unless(remove_button(ctx), !busy));
    let cancel = guard_close(
        ctx.ui,
        MODAL,
        form.is_dirty(),
        ShellAction::CloseProjectEditor.into(),
    );
    let save = if state.is_saving_project() {
        "Saving…"
    } else if form.editing {
        "Save"
    } else {
        "Add Repo"
    };
    row.children(remove)
        .child(spacer())
        .child(disabled_unless(
            text_button(
                ctx,
                "project-cancel",
                "Cancel",
                ButtonVariant::Secondary,
                cancel,
            ),
            !busy,
        ))
        .child(disabled_unless(
            text_button(
                ctx,
                "project-save",
                save,
                ButtonVariant::Primary,
                act(ProjectFormAction::Save),
            ),
            state.can_save_project(),
        ))
}

fn remove_button(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let id = "project-remove";
    let fill = if ctx.is_hovered(id) {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let edge = if ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Remove")
        .with_action(act(ProjectFormAction::AskRemove))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(fill)
        .with_border(Border::new(1.0, edge))
        .with_radius(999.0)
        .child(label(
            "Remove",
            tokens.size_sm,
            FontWeight::Medium,
            tokens.danger,
        ))
}
