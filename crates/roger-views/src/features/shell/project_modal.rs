use super::{dialog_modal, DialogSpec};
use crate::features::settings::widgets::{mix, switch_md};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, ProjectFormAction, Role,
    Shadow, ShellAction, UiAction,
};
use roger_kit::{
    discard_bar, divider, guard_close, hstack, label, paragraph, scroll_area, spacer, text_field,
    ButtonVariant, FieldProps,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    BaseSyncOutcome, ProjectCommand, SetProjectOriginReq, UpdateWorkspaceRepoReq,
};
use roger_state::features::shell::{
    run_field, ProjectForm, RunCommandDraft, RunPart, MAX_RUN_COMMANDS, PROJECT_DESCRIPTION,
    PROJECT_NAME, PROJECT_ORIGIN_URL, PROJECT_PATH, PROJECT_PREFIX, PROJECT_TEAMS,
    PROJECT_VAULT_KEYS, PROJECT_VAULT_PROJECT_ID,
};
use roger_state::logic::integrations::colors::{swatch, BOT_SWATCHES};
use roger_state::AppState;

const MODAL: &str = "project-modal";
const WIDTH: f32 = 520.0;

fn close_button(ctx: &RenderCtx<'_>, test_id: &str, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let bg = if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label("Close")
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_radius(tokens.radius_md)
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(IconKind::X, fg, 16.0))
}

fn action_icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    danger: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let bg = if hovered {
        if danger {
            Color::rgba(tokens.danger.r, tokens.danger.g, tokens.danger.b, 0.14)
        } else {
            tokens.bg_surface_hover
        }
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered {
        if danger {
            tokens.danger
        } else {
            tokens.text_primary
        }
    } else {
        tokens.text_secondary
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .w(24.0)
                .h(24.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(icon, fg, 13.0))
}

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
    dialog_modal(
        ctx,
        DialogSpec {
            id: MODAL,
            open,
            dismiss,
            autofocus: None,
            top_anchored: false,
        },
        || card(ctx, busy),
    )
}

fn act(action: ProjectFormAction) -> UiAction {
    ShellAction::Project(action).into()
}

fn card(ctx: &RenderCtx<'_>, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let title = if form.editing {
        "Edit workspace"
    } else {
        "Add workspace"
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
                .padding(Edges::new(14.0, 12.0, 12.0, 18.0))
                .align(Align::Start)
                .shrink(0.0),
        )
        .child(
            label(title, 15.0, FontWeight::SemiBold, tokens.text_strong)
                .with_role(Role::Heading)
                .with_style(
                    LayoutStyle::default().margin(Edges::new(4.0, 0.0, 0.0, 0.0)),
                ),
        )
        .child(spacer())
        .child(close_button(ctx, "project-close", close).with_disabled(busy));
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

    let name = group(ctx, "Name").child(input(
        ctx,
        PROJECT_NAME,
        "Name",
        &values.name,
        "my-app",
    ));
    let name_style = LayoutStyle::column()
        .gap(6.0)
        .grow(1.0)
        .shrink(1.0)
        .min_w(0.0);
    let prefix = group(ctx, "Ticket prefix")
        .with_style(LayoutStyle::column().gap(6.0).w(130.0).shrink(0.0))
        .child(input_mono(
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
            .child(form_button(
                ctx,
                "project-browse",
                "Browse",
                ButtonVariant::Secondary,
                Some(IconKind::FolderOpen),
                false,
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
        .children(repos_section(ctx))
        .child(path)
        .child(group(ctx, "Default branch (optional)").child(input_mono(
            ctx,
            ProjectForm::DEFAULT_BRANCH_FIELD,
            "Default branch (optional)",
            &values.default_branch,
            "main",
        )))
        .child(group(ctx, "Description (optional)").child(input(
            ctx,
            PROJECT_DESCRIPTION,
            "Description (optional)",
            &values.description,
            "Short note about this workspace",
        )))
        .child(group(ctx, "Linear team keys (optional)").child(input(
            ctx,
            PROJECT_TEAMS,
            "Linear team keys (optional)",
            &values.linear_team_keys,
            "ENG, AOE",
        )))
        .child(group(ctx, "Vault secret keys (comma-separated)").child(input_mono(
            ctx,
            PROJECT_VAULT_KEYS,
            "Vault secret keys (comma-separated)",
            &values.vault_secret_keys,
            "GEMINI_API_KEY, OPENAI_API_KEY",
        )))
        .child(group(ctx, "Bitwarden project ID (optional)").child(input_mono(
            ctx,
            PROJECT_VAULT_PROJECT_ID,
            "Bitwarden project ID (optional)",
            &values.vault_project_id,
            "00000000-0000-0000-0000-000000000000",
        )))
        .child(run_commands(ctx))
        .child(switch_row(
            ctx,
            "project-worktree",
            IconKind::GitFork,
            "Work in isolated worktrees by default",
            "Runs threads in an isolated git worktree so your primary checkout stays untouched. \
             Turn off to edit this workspace in place.",
            values.default_use_worktree,
            ProjectFormAction::ToggleWorktree,
        ))
        .child(switch_row(
            ctx,
            "project-auto-push",
            IconKind::Upload,
            "Sync & push to origin on merge",
            "Fetches and fast-forwards the base branch from origin before merging, then pushes \
             merged commits to origin automatically. Skipped for local-only repos without an \
             origin remote.",
            values.auto_push_on_merge,
            ProjectFormAction::ToggleAutoPush,
        ))
        .children(origin_sync_section(ctx));
    body = body.child(colours(ctx));
    body
}

fn repos_section(ctx: &RenderCtx<'_>) -> Option<Element> {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let project = state.edited_project()?;
    let mut section = Element::column(Role::List)
        .with_test_id("project-repos")
        .with_label("Repos")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(label(
            "Repos",
            12.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
        .child(paragraph(
            "New threads change the main repo unless you pick another.",
            11.5,
            tokens.text_muted,
            1.4,
        ));

    if project.repos.is_empty() && !project.path.is_empty() {
        section = section.child(
            Element::row(Role::ListItem)
                .with_test_id("project-repo-local")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(10.0, 8.0))
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(Element::icon(IconKind::Folder, tokens.text_secondary, 13.0))
                .child(
                    Element::text(
                        project.path.clone(),
                        roger_core::TextStyle {
                            font: FontKind::Mono,
                            size: 12.0,
                            weight: FontWeight::Regular,
                            line_height: 1.35,
                            color: tokens.text_primary,
                            align: roger_core::TextAlign::Left,
                            wrap: true,
                        },
                    )
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                )
                .child(main_repo_badge(ctx)),
        );
    }

    for repo in &project.repos {
        let is_github = repo.github_repo.is_some();
        let primary = repo
            .github_repo
            .as_deref()
            .filter(|gh| !gh.is_empty())
            .unwrap_or(&repo.path);
        let secondary = repo
            .github_repo
            .as_deref()
            .filter(|gh| !gh.is_empty())
            .and_then(|_| (!repo.path.is_empty()).then_some(repo.path.as_str()));
        let updating = state.is_updating_workspace_repo(&project.id, &repo.repo_id);
        let deleting = state.is_deleting_workspace_repo(&project.id, &repo.repo_id);
        let row_busy = updating || deleting;

        let mut text_col = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .gap(2.0)
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0),
            )
            .child(Element::text(
                primary.to_string(),
                roger_core::TextStyle {
                    font: if is_github {
                        FontKind::Sans
                    } else {
                        FontKind::Mono
                    },
                    size: 12.5,
                    weight: FontWeight::Medium,
                    line_height: 1.35,
                    color: tokens.text_primary,
                    align: roger_core::TextAlign::Left,
                    wrap: true,
                },
            ));
        if let Some(local_path) = secondary {
            text_col = text_col.child(Element::text(
                local_path.to_string(),
                roger_core::TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: roger_core::TextAlign::Left,
                    wrap: true,
                },
            ));
        }

        let mut row = Element::row(Role::ListItem)
            .with_test_id(format!("project-repo-{}", repo.repo_id))
            .with_label(primary.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(Element::icon(
                if is_github {
                    IconKind::GitBranch
                } else {
                    IconKind::Folder
                },
                tokens.text_secondary,
                13.0,
            ))
            .child(text_col);

        if repo.is_main {
            row = row.child(main_repo_badge(ctx));
        } else {
            row = row
                .child(disabled_unless(
                    form_button(
                        ctx,
                        &format!("project-repo-{}-main", repo.repo_id),
                        if updating { "Saving…" } else { "Make main" },
                        ButtonVariant::Secondary,
                        None,
                        true,
                        UiAction::run(ProjectCommand::UpdateRepo {
                            project_id: project.id.clone(),
                            repo_id: repo.repo_id.clone(),
                            body: UpdateWorkspaceRepoReq {
                                is_main: Some(true),
                                ..UpdateWorkspaceRepoReq::default()
                            },
                        }),
                    ),
                    !row_busy,
                ))
                .child(disabled_unless(
                    form_button(
                        ctx,
                        &format!("project-repo-{}-remove", repo.repo_id),
                        if deleting { "Removing…" } else { "Remove" },
                        ButtonVariant::Ghost,
                        Some(IconKind::Trash2),
                        true,
                        UiAction::run(ProjectCommand::DeleteRepo {
                            project_id: project.id.clone(),
                            repo_id: repo.repo_id.clone(),
                        }),
                    ),
                    !row_busy,
                ));
        }
        section = section.child(row);
    }

    let raw_add = state.workspace_add_repo_input();
    let adding = state.is_adding_workspace_repo(&project.id);
    let parsed_req = AppState::build_add_repo_req(raw_add);
    let can_add = parsed_req.is_some() && !adding;
    let add_action = parsed_req.map(|body| {
        UiAction::run(ProjectCommand::AddRepo {
            project_id: project.id.clone(),
            body,
        })
    });
    let add_props = FieldProps {
        value: Some(raw_add),
        placeholder: "owner/repo, GitHub URL, or local path",
        font: FontKind::Mono,
        size: 12.0,
        on_submit: can_add.then(|| add_action.clone()).flatten(),
        ..FieldProps::default()
    };
    let add_border = if ctx.ui.is_focused(ProjectForm::ADD_REPO_FIELD) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    let add_input = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .h(31.0)
                .px(9.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, add_border))
        .with_radius(tokens.radius_md)
        .child(
            text_field(ctx.ui, ProjectForm::ADD_REPO_FIELD, add_props, tokens)
                .with_label("Add repo"),
        );
    let submit_action = add_action.unwrap_or_else(|| {
        UiAction::run(ProjectCommand::AddRepo {
            project_id: project.id.clone(),
            body: Default::default(),
        })
    });
    section = section.child(
        Element::row(Role::Region)
            .with_test_id("project-add-repo-row")
            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
            .child(add_input)
            .child(disabled_unless(
                form_button(
                    ctx,
                    "project-add-repo-submit",
                    if adding { "Adding…" } else { "Add repo" },
                    ButtonVariant::Secondary,
                    Some(IconKind::Plus),
                    false,
                    submit_action,
                ),
                can_add,
            )),
    );

    Some(section)
}

fn main_repo_badge(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.accent_soft)
        .with_border(Border::new(1.0, tokens.accent_border))
        .with_radius(tokens.radius_sm)
        .child(label("Main", 10.5, FontWeight::Medium, tokens.accent_text))
}

fn origin_sync_section(ctx: &RenderCtx<'_>) -> Vec<Element> {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let Some(project) = state.edited_project() else {
        return Vec::new();
    };
    let status = state.project_origin_status(&project.id);
    let origin_url = status
        .and_then(|s| s.origin_url.as_deref())
        .filter(|url| !url.is_empty());
    let pinned_remote = project
        .default_node_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && id != "local");
    let needs_origin = matches!(status.map(|s| &s.hub), Some(BaseSyncOutcome::NoOrigin))
        || (pinned_remote && origin_url.is_none());

    let status_badge = status.map(|s| {
        let (text, color) = match &s.hub {
            BaseSyncOutcome::UpToDate => ("Up to date".to_string(), tokens.success),
            BaseSyncOutcome::FastForwarded { .. } => ("Fast-forwarded".to_string(), tokens.success),
            BaseSyncOutcome::SkippedDirty { behind } => {
                (format!("Behind origin by {behind}"), tokens.warning)
            }
            BaseSyncOutcome::SkippedDiverged { ahead, behind } => (
                format!("Diverged (+{ahead} / -{behind})"),
                tokens.warning,
            ),
            BaseSyncOutcome::NoOrigin => ("No origin remote".to_string(), tokens.text_muted),
            BaseSyncOutcome::FetchFailed { error } => {
                (format!("Fetch failed: {error}"), tokens.danger)
            }
        };
        label(text, 11.5, FontWeight::Medium, color)
    });

    let title_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(Element::icon(IconKind::GitBranch, tokens.text_primary, 13.0))
        .child(label(
            "Origin sync",
            13.0,
            FontWeight::Medium,
            tokens.text_primary,
        ))
        .children(status_badge);

    let url_line = match origin_url {
        Some(url) => Element::text(
            url,
            roger_core::TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color: tokens.text_secondary,
                align: roger_core::TextAlign::Left,
                wrap: true,
            },
        ),
        None => paragraph("No origin remote", 11.5, tokens.text_muted, 1.4),
    };

    let info = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .gap(3.0)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0),
        )
        .child(title_row)
        .child(url_line);

    let sync_btn = origin_url.map(|_| {
        let syncing = state.is_syncing_project_origin(&project.id);
        let icon = if syncing {
            IconKind::Loader2
        } else {
            IconKind::Refresh
        };
        disabled_unless(
            form_button(
                ctx,
                "project-origin-sync-btn",
                if syncing { "Syncing…" } else { "Sync" },
                ButtonVariant::Secondary,
                Some(icon),
                true,
                UiAction::run(ProjectCommand::SyncOrigin {
                    project_id: project.id.clone(),
                }),
            ),
            !syncing,
        )
    });

    let status_row = Element::row(Role::Region)
        .with_test_id("project-origin-sync")
        .with_label("Origin sync")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(info)
        .children(sync_btn);

    let mut elements = vec![status_row];
    if needs_origin {
        let raw_url = state.project_origin_url();
        let trimmed = raw_url.trim();
        let setting = state.is_setting_project_origin(&project.id);
        let can_submit = !trimmed.is_empty() && !setting;
        let submit_action = UiAction::run(ProjectCommand::SetOrigin {
            project_id: project.id.clone(),
            body: SetProjectOriginReq {
                origin_url: trimmed.to_string(),
            },
        });
        let url_props = FieldProps {
            value: Some(raw_url),
            placeholder: "git@github.com:org/repo.git",
            font: FontKind::Mono,
            size: 12.0,
            on_submit: can_submit.then(|| submit_action.clone()),
            ..FieldProps::default()
        };
        let border = if ctx.ui.is_focused(PROJECT_ORIGIN_URL) {
            tokens.focus_ring
        } else {
            tokens.border_subtle
        };
        let url_input = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(31.0)
                    .px(9.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_md)
            .child(text_field(ctx.ui, PROJECT_ORIGIN_URL, url_props, tokens).with_label("Origin URL"));
        let note = if pinned_remote {
            "Remote workers need an origin remote to sync this repository."
        } else {
            "Add a git origin remote to sync and push changes across machines."
        };
        let add_card = Element::column(Role::Region)
            .with_test_id("project-add-origin-card")
            .with_label("Add origin")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 10.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                    .child(Element::icon(IconKind::Link2, tokens.text_primary, 13.0))
                    .child(label(
                        "Add origin",
                        12.5,
                        FontWeight::Medium,
                        tokens.text_primary,
                    )),
            )
            .child(paragraph(note, 11.5, tokens.text_muted, 1.4))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                    .child(url_input)
                    .child(disabled_unless(
                        form_button(
                            ctx,
                            "project-add-origin-submit",
                            if setting { "Adding…" } else { "Add origin" },
                            ButtonVariant::Primary,
                            None,
                            false,
                            submit_action,
                        ),
                        can_submit,
                    )),
            );
        elements.push(add_card);
    }
    elements
}

fn prefix_note(ctx: &RenderCtx<'_>) -> Option<Element> {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let (text, color, role, warning) = if let Some(error) = state.project_prefix_error_shown() {
        (error, tokens.danger, Role::Status, false)
    } else if let Some(key) = state.project_prefix_clash() {
        let text = format!(
            "Matches Linear team key “{key}” — internal tickets could look like Linear issues."
        );
        (text, tokens.warning, Role::Region, true)
    } else {
        let prefix = &state.features.shell.project_form.values.ticket_prefix;
        if prefix.is_empty() {
            return None;
        }
        (
            format!("Example ticket: {prefix}-42"),
            tokens.text_muted,
            Role::Region,
            false,
        )
    };
    let mut row = Element::row(role)
        .with_test_id("project-prefix-note")
        .with_label(text.clone())
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Start).shrink(0.0));
    if warning {
        row = row.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 12.0)),
        );
    }
    Some(row.child(paragraph(text, 11.5, color, 1.35)))
}

fn group(ctx: &RenderCtx<'_>, title: &str) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(label(
            title,
            12.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
}

fn input(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    value: &str,
    placeholder: &str,
) -> Element {
    input_with_font(ctx, id, name, value, placeholder, FontKind::Sans)
}

fn input_mono(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    value: &str,
    placeholder: &str,
) -> Element {
    input_with_font(
        ctx,
        id,
        name,
        value,
        placeholder,
        FontKind::Mono.tracked(13.5 * 0.04),
    )
}

fn input_with_font(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    value: &str,
    placeholder: &str,
    font: FontKind,
) -> Element {
    let tokens = ctx.tokens;
    let props = FieldProps {
        value: Some(value),
        placeholder,
        font,
        size: 13.5,
        on_submit: Some(act(ProjectFormAction::Save)),
        ..FieldProps::default()
    };
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .h(32.0)
                .px(10.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_md)
        .child(text_field(ctx.ui, id, props, tokens).with_label(name));
    if ctx.ui.is_focused(id) {
        row = row.with_border(Border::new(1.0, tokens.focus_ring));
    }
    row
}

fn card_input(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    value: &str,
    placeholder: &str,
    mono: bool,
) -> Element {
    let tokens = ctx.tokens;
    let props = FieldProps {
        value: Some(value),
        placeholder,
        font: if mono { FontKind::Mono } else { FontKind::Sans },
        size: if mono { 12.0 } else { 12.5 },
        on_submit: Some(act(ProjectFormAction::Save)),
        ..FieldProps::default()
    };
    let border = if ctx.ui.is_focused(id) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .h(31.0)
                .px(9.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(text_field(ctx.ui, id, props, tokens).with_label(name))
}

fn form_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    compact: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let (bg, fg, border) = match variant {
        ButtonVariant::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            tokens.text_on_accent,
            None,
        ),
        ButtonVariant::Secondary => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
            None,
        ),
        ButtonVariant::Danger => (
            if hovered {
                mix(tokens.danger, Color::BLACK, 0.14)
            } else {
                tokens.danger
            },
            Color::WHITE,
            None,
        ),
        ButtonVariant::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            None,
        ),
    };
    let (h, px, font_size, icon_size) = if compact {
        (26.0, 10.0, 12.0, 13.0)
    } else {
        (30.0, 12.0, 12.5, 14.0)
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_radius(7.0)
        .with_style(
            LayoutStyle::row()
                .h(h)
                .px(px)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    if let Some(edge) = border {
        btn = btn.with_border(Border::new(1.0, edge));
    }
    if let Some(icon) = icon {
        btn = btn.child(Element::icon(icon, fg, icon_size));
    }
    btn.child(label(text, font_size, FontWeight::Medium, fg))
}

fn disabled_unless(element: Element, enabled: bool) -> Element {
    if enabled {
        element
    } else {
        element.with_disabled(true).with_effects(0.45, 0.0, 0.0)
    }
}

fn run_commands(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let runs = &form.values.run_commands;
    let add = disabled_unless(
        form_button(
            ctx,
            "project-add-command",
            "Add command",
            ButtonVariant::Secondary,
            Some(IconKind::Plus),
            true,
            act(ProjectFormAction::AddCommand),
        ),
        runs.len() < MAX_RUN_COMMANDS,
    );
    let header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
        .child(label(
            "Run to test commands (optional)",
            12.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(add);
    let note = |text: &str| paragraph(text, 11.5, tokens.text_muted, 1.4);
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
        list = list.child(note("Maximum of 8 run commands per workspace."));
    }
    list
}

fn command_card(ctx: &RenderCtx<'_>, index: usize, run: &RunCommandDraft) -> Element {
    let tokens = ctx.tokens;
    let form = &ctx.state.features.shell.project_form;
    let key = run.key;
    let mut header = hstack(6.0).child(label(
        "Command",
        11.0,
        FontWeight::Medium,
        tokens.text_muted,
    ));
    if index == 0 && form.values.run_commands.len() > 1 {
        header = header.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(6.0, 1.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.accent_soft)
                .with_border(Border::new(1.0, tokens.accent_border))
                .with_radius(tokens.radius_sm)
                .child(label(
                    "Primary",
                    10.5,
                    FontWeight::Medium,
                    tokens.accent_text,
                )),
        );
    }
    header = header.child(spacer());
    let mut actions = hstack(4.0);
    if index > 0 {
        let (name, tooltip) = if index == 1 {
            ("Make command primary", "Make primary")
        } else {
            ("Move command up", "Move up")
        };
        actions = actions.child(
            action_icon_button(
                ctx,
                &format!("project-command-{key}-up"),
                name,
                IconKind::ArrowUp,
                false,
                act(ProjectFormAction::PromoteCommand(key)),
            )
            .with_tooltip(tooltip),
        );
    }
    actions = actions.child(
        action_icon_button(
            ctx,
            &format!("project-command-{key}-remove"),
            "Remove command",
            IconKind::Trash2,
            true,
            act(ProjectFormAction::RemoveCommand(key)),
        )
        .with_tooltip("Remove command"),
    );
    header = header.child(actions);

    let placeholder = if index == 0 {
        "cargo run -p aoe-studio"
    } else {
        "bun run dev"
    };
    let field = |part, name: &str, value: &str, placeholder: &str, mono: bool| {
        card_input(ctx, &run_field(key, part), name, value, placeholder, mono)
    };
    let subfield = |title: &str, control: Element| {
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .gap(4.0)
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0),
            )
            .child(label(title, 11.0, FontWeight::Medium, tokens.text_muted))
            .child(control)
    };
    let expanded = form.expanded.contains(&key);
    let options_id = format!("project-command-{key}-options");
    let opt_hovered = ctx.is_hovered(&options_id);
    let opt_fg = if opt_hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let options = Element::row(Role::Button)
        .with_test_id(&options_id)
        .with_label("Subfolder & URL")
        .with_checked(Some(expanded))
        .with_action(act(ProjectFormAction::ToggleCommandOptions(key)))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(if opt_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .with_style(
            LayoutStyle::row()
                .h(31.0)
                .px(8.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(Element::icon(chevron, opt_fg, 13.0))
        .child(label("Subfolder & URL", 11.5, FontWeight::Regular, opt_fg));

    let meta_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::End)
                .shrink(0.0),
        )
        .child(subfield(
            "Label",
            field(
                RunPart::Label,
                "Label",
                &run.label,
                if index == 0 {
                    "AoE Studio"
                } else {
                    "Web dev server"
                },
                false,
            ),
        ))
        .child(options);

    let mut card = Element::column(Role::ListItem)
        .with_test_id(format!("project-command-{key}"))
        .with_label(format!("Run command {}", index + 1))
        .with_style(LayoutStyle::column().w_full().p(10.0).gap(8.0).shrink(0.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(header)
        .child(field(
            RunPart::Command,
            "Command",
            &run.command,
            placeholder,
            true,
        ))
        .child(meta_row);
    if expanded {
        let folder = subfield(
            "Subfolder",
            field(RunPart::Folder, "Subfolder", &run.cwd_rel, "apps/web", true),
        );
        let mut url = subfield(
            "URL",
            field(
                RunPart::Url,
                "URL",
                &run.url,
                "http://localhost:5173",
                true,
            ),
        );
        url.style = LayoutStyle::column()
            .gap(4.0)
            .grow(1.4)
            .shrink(1.0)
            .min_w(0.0);
        card = card.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(8.0).shrink(0.0))
                .child(folder)
                .child(url),
        );
    }
    card
}

fn switch_row(
    ctx: &RenderCtx<'_>,
    id: &str,
    icon: IconKind,
    title: &str,
    description: &str,
    on: bool,
    action: ProjectFormAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id);
    let title_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(Element::icon(icon, tokens.text_primary, 13.0))
        .child(label(
            title,
            13.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));
    let text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .gap(3.0)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0),
        )
        .child(title_row)
        .child(paragraph(description, 11.5, tokens.text_muted, 1.4));
    let border = if hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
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
                .padding(Edges::xy(12.0, 10.0))
                .gap(12.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(text)
        .child(switch_md(ctx.ui, id, on, tokens))
}

fn colours(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = swatch(&ctx.state.features.shell.project_form.values.color).id;
    let mut row = Element::row(Role::List)
        .with_test_id("project-colors")
        .with_label("Color")
        .arrow_navigation(true)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::Start),
        );
    for option in &BOT_SWATCHES {
        let id = format!("project-color-{}", option.id);
        let checked = option.id == chosen;
        let [_, red, green, blue] = option.color.to_be_bytes();
        let ring = if checked {
            tokens.text_strong
        } else {
            Color::TRANSPARENT
        };
        let size = if checked { 24.0 } else { 22.0 };
        row = row.child(
            Element::row(Role::Button)
                .with_test_id(id)
                .with_label(option.id)
                .with_checked(Some(checked))
                .with_action(act(ProjectFormAction::SetColor(option.id.to_string())))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(LayoutStyle::row().w(size).h(size).shrink(0.0))
                .with_background(Color::from_rgba8(red, green, blue, 0xff))
                .with_border(Border::new(2.0, ring))
                .with_radius(size * 0.5),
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
        let text = paragraph(question.clone(), 12.5, tokens.text_primary, 1.4);
        let removing = state.is_removing_project();
        return row
            .child(
                Element::row(Role::Status)
                    .with_test_id("project-remove-question")
                    .with_label(question)
                    .with_style(LayoutStyle::row().grow(1.0).shrink(1.0).min_w(0.0))
                    .child(text),
            )
            .child(disabled_unless(
                form_button(
                    ctx,
                    "project-keep",
                    "Cancel",
                    ButtonVariant::Secondary,
                    None,
                    false,
                    act(ProjectFormAction::KeepProject),
                ),
                !busy,
            ))
            .child(disabled_unless(
                form_button(
                    ctx,
                    "project-remove-confirm",
                    if removing {
                        "Removing…"
                    } else {
                        "Remove workspace"
                    },
                    ButtonVariant::Danger,
                    Some(IconKind::Trash2),
                    false,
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
        "Add workspace"
    };
    row.children(remove)
        .child(spacer())
        .child(disabled_unless(
            form_button(
                ctx,
                "project-cancel",
                "Cancel",
                ButtonVariant::Secondary,
                None,
                false,
                cancel,
            ),
            !busy,
        ))
        .child(disabled_unless(
            form_button(
                ctx,
                "project-save",
                save,
                ButtonVariant::Primary,
                None,
                false,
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
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Remove")
        .with_action(act(ProjectFormAction::AskRemove))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(fill)
        .with_radius(7.0)
        .child(Element::icon(IconKind::Trash2, tokens.danger, 13.0))
        .child(label("Remove", 12.5, FontWeight::Medium, tokens.danger))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_view_with;
    use roger_core::{AccentName, Size, ThemeMode, ViewMode};
    use roger_kit::Interaction;
    use roger_protocol::{
        AddWorkspaceRepoReq, ApiCommand, ApiResponse, Project, ProjectReply, WorkspaceRepo,
    };
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn workspace_modal_renders_multi_repo_controls_and_keeps_open_on_add_repo() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        let project = Project {
            id: "ws-1".to_string(),
            name: "Platform".to_string(),
            color: "#1884fc".to_string(),
            repos: vec![
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "gh-main".to_string(),
                    github_repo: Some("acme/web".to_string()),
                    is_main: true,
                    ..Default::default()
                },
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "gh-sec".to_string(),
                    github_repo: Some("acme/api".to_string()),
                    is_main: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        state.projects = vec![project.clone()];
        state.apply_action(ShellAction::OpenProjectEditor(Some("ws-1".to_string())).into());
        state.apply_action(UiAction::InputChanged {
            id: ProjectForm::ADD_REPO_FIELD.to_string(),
            text: "acme/infra".to_string(),
        });

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();
        let frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        let card = frame.ui_tree.find_by_test_id("project-card").unwrap();
        assert_eq!(card.label, "Edit workspace");
        assert!(frame.ui_tree.find_by_test_id("project-repos").is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("project-repo-gh-main")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("project-repo-gh-sec-main")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("project-repo-gh-sec-remove")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("project-add-repo-submit")
            .is_some());

        let mut updated = project;
        updated.repos.push(WorkspaceRepo {
            project_id: "ws-1".to_string(),
            repo_id: "gh-infra".to_string(),
            github_repo: Some("acme/infra".to_string()),
            is_main: false,
            ..Default::default()
        });
        state.apply_response(
            &ApiCommand::Project(ProjectCommand::AddRepo {
                project_id: "ws-1".to_string(),
                body: AddWorkspaceRepoReq {
                    github: Some("acme/infra".to_string()),
                    ..Default::default()
                },
            }),
            ApiResponse::Project(ProjectReply::AddRepo(Box::new(updated))),
        );
        assert!(state.features.shell.project_editor.is_some());
        assert!(state.workspace_add_repo_input().is_empty());
        assert_eq!(state.projects[0].repos.len(), 3);
    }
}
