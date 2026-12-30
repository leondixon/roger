use super::shell::{body, footer, head_with_controls, prose, row, CardButton};
use super::{tool_buttons, tool_note};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, CardsAction, CursorKind, Edges, FontWeight, IconKind, Role, UiAction,
    UiCommand, WorkspaceRepoCardAction,
};
use roger_kit::{
    badge, divider, label, menu, mono_line, spacer, text_field, ButtonVariant, FieldProps,
    MenuItem, Tone,
};
use roger_layout::{Align, Element, LayoutStyle, Placement};
use roger_protocol::{ProjectCommand, RepoCardAction, RepoCardStatus, WorkspaceRepoCard};
use roger_state::features::cards::workspace_repo::workspace_repo_name_field;
use roger_state::DeckCard;

pub fn build_workspace_repo_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let repo_card = deck
        .id
        .strip_prefix("workspace_repo:")
        .and_then(|id| ctx.state.workspace_repo_card(id));
    let Some(card) = repo_card else {
        return base;
    };
    let busy = ctx.state.workspace_repo_busy(&card.id);
    let confirming = matches!(busy, Some(ProjectCommand::ConfirmRepoCard { .. }))
        || card.state == RepoCardStatus::Applying;
    let done = card.state == RepoCardStatus::Done;
    let locked = done || busy.is_some() || card.state != RepoCardStatus::Pending;

    let title = match card.action {
        RepoCardAction::Add => "Add repo to workspace",
        RepoCardAction::Create => "New workspace",
        RepoCardAction::Remove => "Remove repo from workspace",
    };
    let details = card
        .source_title
        .as_deref()
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .map(|source| badge(format!("From: {source}"), Tone::Neutral, tokens))
        .into_iter()
        .collect();

    let mut content = body(ctx, &format!("workspace-repo-body-{}", card.id));
    if done {
        let target = ctx.state.workspace_repo_target(card);
        let message = match card.action {
            RepoCardAction::Add => format!("Added {} to \"{target}\".", card.repo),
            RepoCardAction::Create => {
                format!("Created workspace \"{target}\" with {}.", card.repo)
            }
            RepoCardAction::Remove => format!("Removed {} from \"{target}\".", card.repo),
        };
        content = content.child(banner(
            ctx,
            "workspace-repo-success",
            Tone::Success,
            "",
            &message,
            Vec::new(),
        ));
    }
    let offer = ctx.state.repo_card_tool_offer(card);
    if let Some(error) = ctx.state.workspace_repo_error(card) {
        content = content.child(banner(
            ctx,
            "workspace-repo-error",
            Tone::Danger,
            "",
            error,
            offer
                .as_ref()
                .map(|offer| tool_buttons(ctx, "workspace-repo", offer, None))
                .unwrap_or_default(),
        ));
        content = content.children(
            offer
                .as_ref()
                .and_then(|offer| tool_note(ctx, "workspace-repo", offer)),
        );
    }
    content = content.child(repo_section(ctx, card));
    if !done {
        content = content.child(match card.action {
            RepoCardAction::Create => name_section(ctx, card, locked),
            RepoCardAction::Add | RepoCardAction::Remove => workspace_section(ctx, card, locked),
        });
        if let Some(note) = effect_note(card) {
            content = content.child(
                prose(&note, 12.0, FontWeight::Regular, tokens.text_secondary)
                    .with_test_id("workspace-repo-note")
                    .with_label(note),
            );
        }
    }

    let (left, right) = if done {
        (
            Vec::new(),
            vec![CardButton::new(
                "workspace-repo-done",
                "Done",
                action(card, WorkspaceRepoCardAction::Dismiss),
            )
            .variant(ButtonVariant::Primary)
            .enabled(busy.is_none())
            .build(ctx)],
        )
    } else {
        let confirm_label = match (card.action, confirming) {
            (RepoCardAction::Add, false) => "Add repo",
            (RepoCardAction::Add, true) => "Adding…",
            (RepoCardAction::Create, false) => "Create workspace",
            (RepoCardAction::Create, true) => "Creating…",
            (RepoCardAction::Remove, false) => "Remove repo",
            (RepoCardAction::Remove, true) => "Removing…",
        };
        (
            vec![CardButton::new(
                "workspace-repo-cancel",
                "Cancel",
                action(card, WorkspaceRepoCardAction::Dismiss),
            )
            .variant(ButtonVariant::Ghost)
            .enabled(busy.is_none() && card.state != RepoCardStatus::Applying)
            .build(ctx)],
            vec![CardButton::new(
                "workspace-repo-confirm",
                confirm_label,
                action(card, WorkspaceRepoCardAction::Confirm),
            )
            .variant(ButtonVariant::Primary)
            .enabled(ctx.state.workspace_repo_can_confirm(card))
            .build(ctx)],
        )
    };

    base.child(head_with_controls(
        ctx,
        title,
        tokens.accent_text,
        details,
        None,
        (index, total),
    ))
    .child(divider(tokens))
    .child(content)
    .child(divider(tokens))
    .child(footer(left, right))
}

fn action(card: &WorkspaceRepoCard, action: WorkspaceRepoCardAction) -> UiAction {
    CardsAction::WorkspaceRepo {
        card_id: card.id.clone(),
        action,
    }
    .into()
}

fn section(ctx: &RenderCtx<'_>, title: &str) -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
        .child(label(
            title,
            11.0,
            FontWeight::SemiBold,
            ctx.tokens.text_muted,
        ))
}

fn repo_section(ctx: &RenderCtx<'_>, card: &WorkspaceRepoCard) -> Element {
    let tokens = ctx.tokens;
    let mut line = row().child(
        mono_line(&card.repo, 12.5, tokens.text_primary)
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0))
            .with_test_id("workspace-repo-repo")
            .with_label(card.repo.clone()),
    );
    line.style.min_width = roger_layout::Dim::Px(0.0);
    if let Some(private) = card.private {
        let visibility = if private {
            "private, verified"
        } else {
            "public, verified"
        };
        line = line.child(
            badge(visibility, Tone::Success, tokens).with_test_id("workspace-repo-visibility"),
        );
    }
    section(ctx, "Repository").child(line)
}

fn name_section(ctx: &RenderCtx<'_>, card: &WorkspaceRepoCard, locked: bool) -> Element {
    let tokens = ctx.tokens;
    let field_id = workspace_repo_name_field(&card.id);
    let editor = text_field(
        ctx.ui,
        &field_id,
        FieldProps {
            value: Some(ctx.state.workspace_repo_name(card)),
            placeholder: "Workspace name",
            size: tokens.size_sm,
            on_submit: (!locked).then(|| action(card, WorkspaceRepoCardAction::Confirm)),
            ..Default::default()
        },
        tokens,
    )
    .with_label("Workspace name")
    .with_disabled(locked);
    let border = if !locked && ctx.is_focused(&field_id) {
        tokens.accent_border
    } else {
        tokens.border_medium
    };
    let input = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .child(editor);
    section(ctx, "Workspace name").child(if locked {
        input.with_effects(0.65, 0.0, 0.0)
    } else {
        input
    })
}

fn workspace_section(ctx: &RenderCtx<'_>, card: &WorkspaceRepoCard, locked: bool) -> Element {
    let tokens = ctx.tokens;
    let trigger_id = "workspace-repo-select";
    let menu_id = format!("workspace-repo-menu-{}", card.id);
    let chosen = ctx.state.workspace_repo_choice(card);
    let text = chosen.map_or("Choose a workspace", |choice| choice.name.as_str());
    let focused = !locked && ctx.is_focused(trigger_id);
    let mut trigger = Element::row(Role::Button)
        .with_test_id(trigger_id)
        .with_label(format!("Workspace: {text}"))
        .with_disabled(locked)
        .with_focusable(!locked)
        .with_focused(focused)
        .with_cursor(if locked {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 7.0))
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .with_background(if !locked && ctx.is_hovered(trigger_id) {
            tokens.bg_surface_hover
        } else {
            tokens.bg_elevated
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(tokens.radius_sm)
        .child(label(text, 12.5, FontWeight::Regular, tokens.text_primary).ellipsis())
        .child(spacer())
        .child(Element::icon(
            IconKind::ChevronDown,
            tokens.text_muted,
            13.0,
        ));
    if locked {
        trigger = trigger.with_effects(0.65, 0.0, 0.0);
    } else {
        trigger = trigger.with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: menu_id.clone(),
            anchor: AnchorTo::Node(trigger_id.to_string()),
        }));
    }
    let items = card
        .choices
        .iter()
        .map(|choice| {
            MenuItem::new(
                format!("workspace-repo-choice-{}", choice.project_id),
                choice.name.clone(),
                action(
                    card,
                    WorkspaceRepoCardAction::PickWorkspace(choice.project_id.clone()),
                ),
            )
            .checked(chosen.is_some_and(|picked| picked.project_id == choice.project_id))
        })
        .collect();
    let mut column = section(ctx, "Workspace").child(trigger);
    if let Some(list) = menu(ctx.ui, &menu_id, Placement::default(), items, tokens) {
        column = column.child(list);
    }
    column
}

fn effect_note(card: &WorkspaceRepoCard) -> Option<String> {
    match card.action {
        RepoCardAction::Add | RepoCardAction::Create => card
            .clone_destination
            .as_deref()
            .filter(|destination| !destination.is_empty())
            .map(|destination| format!("Clone: on first use, into {destination}")),
        RepoCardAction::Remove => Some(
            "Only the workspace membership is removed. The local clone and its history stay."
                .to_string(),
        ),
    }
}
