use crate::features::cards::blocked::blocker_chip;
use crate::features::cards::head::{node_label, node_menu_items, node_status_color};
use crate::features::routing_badge::{
    classification_badge, slot_chip, work_type_color, work_type_menu_popover, BadgeSize,
};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, ChatsAction, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, Role,
    SubmitKey, TextAlign, TextStyle, UiAction, UiCommand,
};
use roger_kit::{
    button, divider, label, menu, mono_line, paragraph, text_field, ButtonVariant, FieldProps,
    MenuItem,
};
use roger_layout::{Align, Dim, Element, ElementKind, LayoutStyle, Placement, Side};
use roger_protocol::{
    OrchTask, OrchTaskBlocker, OrchTaskStatus, OrchThreadProposal, ThreadProposalDeliveryOutcome,
    ThreadProposalStatus, NO_REPO_PROJECT_ID,
};
use roger_state::features::chats::ThreadProposalEditDraft;
use roger_state::fields::{proposal_prompt_field, proposal_title_field};

const PROMPT_PREVIEW_CHARS: usize = 220;

pub fn thread_proposal_list(
    ctx: &RenderCtx<'_>,
    proposals: &[OrchThreadProposal],
) -> Option<Element> {
    if proposals.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let mut list = Element::column(Role::Region)
        .with_label("Proposed threads")
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(divider(tokens));
    for proposal in proposals {
        list = list.child(proposal_row(ctx, proposal)).child(divider(tokens));
    }
    Some(list)
}

fn proposal_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    if let Some(draft) = ctx
        .state
        .features
        .chats
        .editing_proposal
        .as_ref()
        .filter(|draft| draft.proposal_id == proposal.id)
    {
        return edit_row(ctx, proposal, draft);
    }
    match proposal.status {
        ThreadProposalStatus::Pending => pending_row(ctx, proposal),
        ThreadProposalStatus::Started => started_row(ctx, proposal),
        ThreadProposalStatus::Dismissed => dismissed_row(ctx, proposal),
    }
}

fn pending_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    if proposal.kind.is_send_message() {
        return pending_send_message_row(ctx, proposal);
    }
    let tokens = ctx.tokens;
    let chats = &ctx.state.features.chats;
    let starting = chats.starting_proposals.contains(&proposal.id);
    let routing = ctx
        .state
        .preview_proposal_routing(&proposal.work_type, proposal.routing_slot);
    let (project_name, project_color) = resolve_project(ctx, proposal.project_id.as_deref());
    let work_type = if proposal.work_type.trim().is_empty() {
        routing.work_type.as_str()
    } else {
        proposal.work_type.trim()
    };

    let parts = roger_protocol::RoutingBadgeParts {
        slot: Some(routing.slot),
        work_type: (!work_type.is_empty()).then(|| work_type.to_string()),
        work_type_usual_slot: Some(routing.default_slot),
        model_label: routing.model_label.clone(),
    };

    let mut meta = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .child(color_dot(project_color))
        .child(label(project_name, 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis())
        .child(dot_sep(ctx))
        .child(classification_badge(&parts, tokens, BadgeSize::Regular));
    if let Some(work_key) = proposal
        .work_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        meta = meta
            .child(dot_sep(ctx))
            .child(mono_line(work_key, 10.5, tokens.text_muted));
    }

    let mut start_btn = compact_button(
        ctx,
        &format!("proposal-start-{}", proposal.id),
        if starting {
            "Starting…"
        } else {
            "Start thread"
        },
        ButtonVariant::Secondary,
        Some(if starting {
            IconKind::Loader2
        } else {
            IconKind::ArrowUpRight
        }),
        ChatsAction::StartThreadProposal {
            proposal_id: proposal.id.clone(),
        }
        .into(),
    );
    let mut edit_btn = compact_button(
        ctx,
        &format!("proposal-edit-{}", proposal.id),
        "Edit",
        ButtonVariant::Ghost,
        None,
        ChatsAction::EditThreadProposal {
            proposal_id: proposal.id.clone(),
        }
        .into(),
    );
    let mut dismiss_btn = compact_button(
        ctx,
        &format!("proposal-dismiss-{}", proposal.id),
        "Dismiss",
        ButtonVariant::Ghost,
        None,
        ChatsAction::DismissThreadProposal {
            proposal_id: proposal.id.clone(),
            dismissed: true,
        }
        .into(),
    );
    if starting {
        start_btn = start_btn.with_disabled(true).with_effects(0.6, 0.0, 0.0);
        edit_btn = edit_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
        dismiss_btn = dismiss_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }

    let mut actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(start_btn);

    if !ctx.state.workers.is_empty() || proposal.requested_node_id.is_some() {
        let node_btn_id = format!("proposal-node-btn-{}", proposal.id);
        let node_menu_id = format!("proposal-node-menu-{}", proposal.id);
        let resolved = ctx.state.resolved_proposal_node(proposal);
        let display = node_label(ctx, Some(&resolved));
        let open = ctx.ui.popovers.anchor(&node_menu_id).is_some();
        let hovered = ctx.is_hovered(&node_btn_id);
        let icon_color = node_status_color(ctx, Some(&resolved)).unwrap_or(tokens.text_muted);
        let mut node_btn = selector_trigger(
            ctx,
            &node_btn_id,
            &node_menu_id,
            format!("Execution machine: {display}"),
            open || hovered,
        )
        .child(Element::icon(IconKind::Server, icon_color, 11.0))
        .child(
            label(
                display,
                11.0,
                FontWeight::Medium,
                if open || hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            )
            .ellipsis(),
        )
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
        if starting {
            node_btn = node_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
        }
        let placement = Placement {
            side: Side::Bottom,
            align: Align::Start,
            offset: 4.0,
        };
        let proposal_id = proposal.id.clone();
        let node_popover = open.then(|| {
            let items = node_menu_items(
                ctx,
                &format!("proposal-node-opt-{}", proposal.id),
                Some(resolved.as_str()),
                move |node_id| {
                    ChatsAction::SetThreadProposalNode {
                        proposal_id: proposal_id.clone(),
                        node_id,
                    }
                    .into()
                },
            );
            menu(ctx.ui, &node_menu_id, placement, items, tokens)
        });
        actions = actions.child(node_btn).children(node_popover.flatten());
    }

    let actions = actions.child(edit_btn).child(dismiss_btn);

    let mut row = Element::column(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(proposal.title.clone())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .py(10.0)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                proposal.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.5,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().w_full().min_w(0.0)),
        )
        .child(meta)
        .children(blocker_line(ctx, proposal, starting));

    if let Some(preview) = truncate_preview(&proposal.prompt) {
        row = row.child(
            paragraph(preview, 12.0, tokens.text_secondary, 1.45)
                .with_style(LayoutStyle::default().w_full().min_w(0.0)),
        );
    }

    if let Some(err) = chats.proposal_errors.get(&proposal.id) {
        row = row.child(error_line(ctx, &proposal.id, err));
    }

    row.child(actions)
}

fn blocker_line(
    ctx: &RenderCtx<'_>,
    proposal: &OrchThreadProposal,
    starting: bool,
) -> Vec<Element> {
    let tokens = ctx.tokens;
    proposal
        .blocked_by
        .iter()
        .map(|blocker| {
            let line = Element::row(Role::Region).with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            );
            let line = if blocker.title.is_empty() {
                line.child(
                    label(
                        format!("No thread matches “{}”", blocker.id),
                        11.0,
                        FontWeight::Medium,
                        tokens.warning,
                    )
                    .ellipsis(),
                )
            } else {
                let chip = OrchTaskBlocker {
                    task_id: blocker.id.clone(),
                    title: blocker.title.clone(),
                    ..Default::default()
                };
                line.child(label(
                    "Starts after",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(blocker_chip(ctx, &chip))
                .child(label(
                    "is merged",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ))
            };
            let mut remove = compact_button(
                ctx,
                &format!("proposal-unblock-{}-{}", proposal.id, blocker.id),
                "Remove",
                ButtonVariant::Ghost,
                None,
                ChatsAction::RemoveThreadProposalBlocker {
                    proposal_id: proposal.id.clone(),
                    blocker_id: blocker.id.clone(),
                }
                .into(),
            );
            if starting {
                remove = remove.with_disabled(true).with_effects(0.5, 0.0, 0.0);
            }
            line.child(remove)
        })
        .collect()
}

fn pending_send_message_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    let tokens = ctx.tokens;
    let chats = &ctx.state.features.chats;
    let starting = chats.starting_proposals.contains(&proposal.id);
    let target_task = proposal
        .target_task_id
        .as_deref()
        .and_then(|id| ctx.state.task_by_id(id));
    let badge = target_badge_label(ctx, proposal, target_task);
    let header_title = if proposal.title.trim().is_empty() {
        format!("Message to {badge}")
    } else {
        proposal.title.clone()
    };

    let meta = match target_task {
        Some(task) => {
            let (status_text, status_color) = target_status_display(ctx, task);
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0)
                        .clip(),
                )
                .child(label(
                    "Message to",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(color_dot(status_color))
                .child(mono_line(badge.clone(), 10.5, tokens.text_primary))
                .child(dot_sep(ctx))
                .child(
                    label(
                        task.title.clone(),
                        11.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    )
                    .ellipsis()
                    .with_style(LayoutStyle::default().min_w(0.0)),
                )
                .child(dot_sep(ctx))
                .child(mono_line(status_text, 10.5, status_color))
        }
        None => Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .clip(),
            )
            .child(color_dot(tokens.text_muted))
            .child(label(
                "Target thread unavailable",
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            )),
    };

    let reopen_warning = target_task.and_then(|task| match task.status {
        OrchTaskStatus::Completed => Some("Completed — will reopen thread"),
        OrchTaskStatus::Cancelled => Some("Cancelled — will reopen thread"),
        _ => None,
    });

    let send_label = if starting {
        "Sending…"
    } else {
        match target_task.map(|task| task.status) {
            Some(OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval) => "Queue message",
            Some(OrchTaskStatus::Completed | OrchTaskStatus::Cancelled) => "Reopen & send",
            _ => "Send message",
        }
    };

    let mut send_btn = compact_button(
        ctx,
        &format!("proposal-start-{}", proposal.id),
        send_label,
        ButtonVariant::Secondary,
        Some(if starting {
            IconKind::Loader2
        } else {
            IconKind::Send
        }),
        ChatsAction::StartThreadProposal {
            proposal_id: proposal.id.clone(),
        }
        .into(),
    );
    let mut edit_btn = compact_button(
        ctx,
        &format!("proposal-edit-{}", proposal.id),
        "Edit",
        ButtonVariant::Ghost,
        None,
        ChatsAction::EditThreadProposal {
            proposal_id: proposal.id.clone(),
        }
        .into(),
    );
    let mut dismiss_btn = compact_button(
        ctx,
        &format!("proposal-dismiss-{}", proposal.id),
        "Dismiss",
        ButtonVariant::Ghost,
        None,
        ChatsAction::DismissThreadProposal {
            proposal_id: proposal.id.clone(),
            dismissed: true,
        }
        .into(),
    );
    if starting {
        send_btn = send_btn.with_disabled(true).with_effects(0.6, 0.0, 0.0);
        edit_btn = edit_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
        dismiss_btn = dismiss_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    } else if target_task.is_none() {
        send_btn = send_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }

    let actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(send_btn)
        .child(edit_btn)
        .child(dismiss_btn);

    let mut row = Element::column(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(header_title.clone())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .py(10.0)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                header_title,
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.5,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().w_full().min_w(0.0)),
        )
        .child(meta);

    if let Some(warning_text) = reopen_warning {
        row = row.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 11.0))
                .child(label(
                    warning_text,
                    11.0,
                    FontWeight::Medium,
                    tokens.warning,
                )),
        );
    }

    if let Some(preview) = truncate_preview(&proposal.prompt) {
        row = row.child(
            paragraph(preview, 12.0, tokens.text_secondary, 1.45)
                .with_style(LayoutStyle::default().w_full().min_w(0.0)),
        );
    }

    if let Some(err) = chats.proposal_errors.get(&proposal.id) {
        row = row.child(error_line(ctx, &proposal.id, err));
    }

    row.child(actions)
}

fn edit_row(
    ctx: &RenderCtx<'_>,
    proposal: &OrchThreadProposal,
    draft: &ThreadProposalEditDraft,
) -> Element {
    if proposal.kind.is_send_message() {
        return edit_send_message_row(ctx, proposal);
    }
    let tokens = ctx.tokens;
    let chats = &ctx.state.features.chats;
    let title_id = proposal_title_field(&proposal.id);
    let prompt_id = proposal_prompt_field(&proposal.id);
    let title_value = ctx.state.field_text(&title_id);
    let prompt_value = ctx.state.field_text(&prompt_id);
    let routing = ctx
        .state
        .preview_proposal_routing(&draft.work_type, draft.routing_slot);

    let title_input = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(8.0, 5.0))
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(
            text_field(
                ctx.ui,
                &title_id,
                FieldProps {
                    value: Some(title_value),
                    placeholder: "Thread title",
                    size: 12.5,
                    lines: 1..=1,
                    submit_key: SubmitKey::Enter,
                    on_submit: Some(
                        ChatsAction::SaveThreadProposal {
                            proposal_id: proposal.id.clone(),
                            start: false,
                        }
                        .into(),
                    ),
                    spellcheck: true,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label("Thread title")
            .with_style(LayoutStyle::default().w_full()),
        );

    let repo_btn_id = format!("proposal-repo-btn-{}", proposal.id);
    let repo_menu_id = format!("proposal-repo-menu-{}", proposal.id);
    let (repo_name, repo_color) = resolve_project(ctx, draft.project_id.as_deref());
    let repo_open = ctx.ui.popovers.anchor(&repo_menu_id).is_some();
    let repo_hovered = ctx.is_hovered(&repo_btn_id);
    let repo_btn = selector_trigger(
        ctx,
        &repo_btn_id,
        &repo_menu_id,
        format!("Target repository: {repo_name}"),
        repo_open || repo_hovered,
    )
    .child(color_dot(repo_color))
    .child(
        label(
            repo_name,
            11.0,
            FontWeight::Medium,
            if repo_open || repo_hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        )
        .ellipsis(),
    )
    .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));

    let wt_btn_id = format!("proposal-work-type-btn-{}", proposal.id);
    let wt_menu_id = format!("proposal-work-type-menu-{}", proposal.id);
    let wt_display = if draft.work_type.trim().is_empty() {
        routing.work_type.as_str()
    } else {
        draft.work_type.trim()
    };
    let wt_open = ctx.ui.popovers.anchor(&wt_menu_id).is_some();
    let wt_hovered = ctx.is_hovered(&wt_btn_id);
    let wt_ink = work_type_color(wt_display, Some(routing.slot), tokens);
    let wt_btn = selector_trigger(
        ctx,
        &wt_btn_id,
        &wt_menu_id,
        format!("Work type: {wt_display}"),
        wt_open || wt_hovered,
    )
    .child(mono_line(wt_display, 10.5, wt_ink))
    .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));

    let placement = Placement {
        side: Side::Bottom,
        align: Align::Start,
        offset: 4.0,
    };
    let repo_popover = repo_open.then(|| {
        let mut items = Vec::new();
        items.push(
            MenuItem::new(
                format!("proposal-repo-opt-{}-none", proposal.id),
                "No repo (Research)",
                ChatsAction::SetThreadProposalProject {
                    proposal_id: proposal.id.clone(),
                    project_id: None,
                }
                .into(),
            )
            .checked(draft.project_id.is_none()),
        );
        for (id, name, _color) in ctx.state.available_target_projects() {
            items.push(
                MenuItem::new(
                    format!("proposal-repo-opt-{}-{id}", proposal.id),
                    name,
                    ChatsAction::SetThreadProposalProject {
                        proposal_id: proposal.id.clone(),
                        project_id: Some(id.clone()),
                    }
                    .into(),
                )
                .checked(draft.project_id.as_deref() == Some(id.as_str())),
            );
        }
        menu(ctx.ui, &repo_menu_id, placement, items, tokens)
    });
    let proposal_id_wt = proposal.id.clone();
    let wt_popover = wt_open.then(|| {
        work_type_menu_popover(
            ctx,
            &wt_menu_id,
            placement,
            ctx.state.available_work_types(),
            Some(draft.work_type.as_str()),
            &format!("proposal-work-type-opt-{}", proposal.id),
            move |slug| {
                ChatsAction::SetThreadProposalWorkType {
                    proposal_id: proposal_id_wt.clone(),
                    work_type: slug,
                }
                .into()
            },
        )
    });

    let mut selectors = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .child(repo_btn)
        .children(repo_popover.flatten())
        .child(wt_btn)
        .children(wt_popover.flatten());

    if !ctx.state.workers.is_empty() || draft.requested_node_id.is_some() {
        let node_btn_id = format!("proposal-edit-node-btn-{}", proposal.id);
        let node_menu_id = format!("proposal-edit-node-menu-{}", proposal.id);
        let resolved = draft
            .requested_node_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
            .map(str::to_string)
            .unwrap_or_else(|| ctx.state.preview_target_node(draft.project_id.as_deref()));
        let display = node_label(ctx, Some(&resolved));
        let open = ctx.ui.popovers.anchor(&node_menu_id).is_some();
        let hovered = ctx.is_hovered(&node_btn_id);
        let icon_color = node_status_color(ctx, Some(&resolved)).unwrap_or(tokens.text_muted);
        let node_btn = selector_trigger(
            ctx,
            &node_btn_id,
            &node_menu_id,
            format!("Execution machine: {display}"),
            open || hovered,
        )
        .child(Element::icon(IconKind::Server, icon_color, 11.0))
        .child(
            label(
                display,
                11.0,
                FontWeight::Medium,
                if open || hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            )
            .ellipsis(),
        )
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
        let proposal_id = proposal.id.clone();
        let node_popover = open.then(|| {
            let items = node_menu_items(
                ctx,
                &format!("proposal-edit-node-opt-{}", proposal.id),
                Some(resolved.as_str()),
                move |node_id| {
                    ChatsAction::SetThreadProposalNode {
                        proposal_id: proposal_id.clone(),
                        node_id,
                    }
                    .into()
                },
            );
            menu(ctx.ui, &node_menu_id, placement, items, tokens)
        });
        selectors = selectors.child(node_btn).children(node_popover.flatten());
    }

    let default_overrides = roger_protocol::WorkTypeIndexOverrides::default();
    let overrides = ctx
        .state
        .settings
        .as_ref()
        .map_or(&default_overrides, |s| &s.work_type_index_overrides);
    let wt_entry = roger_protocol::lookup_work_type(&draft.work_type, overrides);
    let allowed_slots = wt_entry
        .as_ref()
        .map(|e| e.allowed_slots.clone())
        .filter(|slots| !slots.is_empty())
        .unwrap_or_else(|| vec![routing.slot]);
    let default_slot = wt_entry
        .as_ref()
        .map_or(routing.default_slot, |e| e.default_slot);
    let slot_btn_id = format!("proposal-slot-btn-{}", proposal.id);
    let slot_menu_id = format!("proposal-slot-menu-{}", proposal.id);
    let slot_open = ctx.ui.popovers.anchor(&slot_menu_id).is_some();
    let slot_hovered = ctx.is_hovered(&slot_btn_id);
    let slot_btn = selector_trigger(
        ctx,
        &slot_btn_id,
        &slot_menu_id,
        format!("Routing slot: {}", routing.slot.label()),
        slot_open || slot_hovered,
    )
    .child(slot_chip(routing.slot, tokens, BadgeSize::Regular))
    .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
    let slot_popover = slot_open.then(|| {
        let items: Vec<MenuItem> = allowed_slots
            .iter()
            .map(|&slot| {
                let text = if slot == default_slot {
                    format!("{} (usual)", slot.label())
                } else {
                    slot.label().to_string()
                };
                MenuItem::new(
                    format!("proposal-slot-opt-{}-{}", proposal.id, slot.as_str()),
                    text,
                    ChatsAction::SetThreadProposalSlot {
                        proposal_id: proposal.id.clone(),
                        routing_slot: (slot != default_slot).then_some(slot),
                    }
                    .into(),
                )
                .checked(slot == routing.slot)
            })
            .collect();
        menu(ctx.ui, &slot_menu_id, placement, items, tokens)
    });

    let selectors = selectors
        .child(slot_btn)
        .children(slot_popover.flatten())
        .child(
            mono_line(format!("→ {}", routing.model_label), 10.5, tokens.text_muted).ellipsis(),
        );

    let prompt_input = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(8.0, 6.0))
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(
            text_field(
                ctx.ui,
                &prompt_id,
                FieldProps {
                    value: Some(prompt_value),
                    placeholder: "Prompt for the new thread…",
                    size: 12.0,
                    lines: 3..=6,
                    submit_key: SubmitKey::CmdEnter,
                    on_submit: Some(
                        ChatsAction::SaveThreadProposal {
                            proposal_id: proposal.id.clone(),
                            start: true,
                        }
                        .into(),
                    ),
                    spellcheck: true,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label("Thread prompt")
            .with_style(LayoutStyle::default().w_full()),
        );

    let actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(compact_button(
            ctx,
            &format!("proposal-save-start-{}", proposal.id),
            "Save & Start",
            ButtonVariant::Secondary,
            Some(IconKind::ArrowUpRight),
            ChatsAction::SaveThreadProposal {
                proposal_id: proposal.id.clone(),
                start: true,
            }
            .into(),
        ))
        .child(compact_button(
            ctx,
            &format!("proposal-save-{}", proposal.id),
            "Save",
            ButtonVariant::Ghost,
            None,
            ChatsAction::SaveThreadProposal {
                proposal_id: proposal.id.clone(),
                start: false,
            }
            .into(),
        ))
        .child(compact_button(
            ctx,
            &format!("proposal-cancel-{}", proposal.id),
            "Cancel",
            ButtonVariant::Ghost,
            None,
            ChatsAction::CancelThreadProposalEdit.into(),
        ));

    let mut row = Element::column(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(format!("Edit {}", proposal.title))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .py(10.0)
                .gap(7.0)
                .shrink(0.0),
        )
        .child(title_input)
        .child(selectors)
        .child(prompt_input);

    if let Some(err) = chats.proposal_errors.get(&proposal.id) {
        row = row.child(error_line(ctx, &proposal.id, err));
    }

    row.child(actions)
}

fn edit_send_message_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    let tokens = ctx.tokens;
    let chats = &ctx.state.features.chats;
    let prompt_id = proposal_prompt_field(&proposal.id);
    let prompt_value = ctx.state.field_text(&prompt_id);
    let target_task = proposal
        .target_task_id
        .as_deref()
        .and_then(|id| ctx.state.task_by_id(id));
    let badge = target_badge_label(ctx, proposal, target_task);
    let header_text = match target_task {
        Some(task) => format!("Message to {badge} · {}", task.title),
        None => format!("Message to {badge}"),
    };

    let prompt_input = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(8.0, 6.0))
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(
            text_field(
                ctx.ui,
                &prompt_id,
                FieldProps {
                    value: Some(prompt_value),
                    placeholder: "Message to send to thread",
                    size: 12.0,
                    lines: 3..=6,
                    submit_key: SubmitKey::CmdEnter,
                    on_submit: Some(
                        ChatsAction::SaveThreadProposal {
                            proposal_id: proposal.id.clone(),
                            start: true,
                        }
                        .into(),
                    ),
                    spellcheck: true,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label("Message to send to thread")
            .with_style(LayoutStyle::default().w_full()),
        );

    let mut save_send_btn = compact_button(
        ctx,
        &format!("proposal-save-start-{}", proposal.id),
        "Save & Send",
        ButtonVariant::Secondary,
        Some(IconKind::Send),
        ChatsAction::SaveThreadProposal {
            proposal_id: proposal.id.clone(),
            start: true,
        }
        .into(),
    );
    if target_task.is_none() {
        save_send_btn = save_send_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }

    let actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(save_send_btn)
        .child(compact_button(
            ctx,
            &format!("proposal-save-{}", proposal.id),
            "Save",
            ButtonVariant::Ghost,
            None,
            ChatsAction::SaveThreadProposal {
                proposal_id: proposal.id.clone(),
                start: false,
            }
            .into(),
        ))
        .child(compact_button(
            ctx,
            &format!("proposal-cancel-{}", proposal.id),
            "Cancel",
            ButtonVariant::Ghost,
            None,
            ChatsAction::CancelThreadProposalEdit.into(),
        ));

    let mut row = Element::column(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(format!("Edit {}", proposal.title))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .py(10.0)
                .gap(7.0)
                .shrink(0.0),
        )
        .child(
            label(header_text, 11.5, FontWeight::SemiBold, tokens.text_strong)
                .ellipsis()
                .with_style(LayoutStyle::default().w_full().min_w(0.0)),
        )
        .child(prompt_input);

    if let Some(err) = chats.proposal_errors.get(&proposal.id) {
        row = row.child(error_line(ctx, &proposal.id, err));
    }

    row.child(actions)
}

fn started_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    if proposal.kind.is_send_message() {
        return started_send_message_row(ctx, proposal);
    }
    let tokens = ctx.tokens;
    let badge_text = started_badge_label(ctx, proposal);
    let mut row = Element::row(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(proposal.title.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .py(8.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(color_dot(tokens.success))
        .child(mono_line(badge_text, 10.5, tokens.text_secondary))
        .child(
            label(
                proposal.title.clone(),
                12.0,
                FontWeight::Regular,
                tokens.text_primary,
            )
            .ellipsis()
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );

    if let Some(task_id) = proposal.spawned_task_id.as_ref() {
        row = row.child(compact_button(
            ctx,
            &format!("proposal-open-{}", proposal.id),
            "Open thread",
            ButtonVariant::Ghost,
            Some(IconKind::ArrowUpRight),
            UiAction::OpenThreadCard(task_id.clone()),
        ));
    }

    row
}

fn started_send_message_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    let tokens = ctx.tokens;
    let target_task = proposal
        .target_task_id
        .as_deref()
        .and_then(|id| ctx.state.task_by_id(id));
    let badge = target_badge_label(ctx, proposal, target_task);
    let prefix = match proposal.delivery_outcome {
        Some(ThreadProposalDeliveryOutcome::Queued) => "Queued",
        _ => "Sent",
    };
    let summary = proposal_display_summary(proposal);
    let mut row = Element::row(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(summary.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .py(8.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(color_dot(tokens.success))
        .child(mono_line(
            format!("{prefix} · {badge}"),
            10.5,
            tokens.text_secondary,
        ))
        .child(
            label(summary, 12.0, FontWeight::Regular, tokens.text_primary)
                .ellipsis()
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );

    if let Some(task_id) = proposal.target_task_id.as_ref() {
        row = row.child(compact_button(
            ctx,
            &format!("proposal-open-{}", proposal.id),
            "Open thread",
            ButtonVariant::Ghost,
            Some(IconKind::ArrowUpRight),
            UiAction::OpenThreadCard(task_id.clone()),
        ));
    }

    row
}

fn dismissed_row(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> Element {
    let tokens = ctx.tokens;
    let summary = proposal_display_summary(proposal);
    Element::row(Role::Region)
        .with_test_id(format!("thread-proposal-{}", proposal.id))
        .with_label(format!("Dismissed · {summary}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .py(7.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(
                format!("Dismissed · {summary}"),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis()
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        )
        .child(compact_button(
            ctx,
            &format!("proposal-undo-{}", proposal.id),
            "Undo",
            ButtonVariant::Ghost,
            None,
            ChatsAction::DismissThreadProposal {
                proposal_id: proposal.id.clone(),
                dismissed: false,
            }
            .into(),
        ))
}

fn proposal_display_summary(proposal: &OrchThreadProposal) -> String {
    let title = proposal.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    proposal
        .prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Message")
        .to_string()
}

fn task_badge_label(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<String> {
    if let Some(key) = task
        .work_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(key.to_string());
    }
    if task.ticket_number > 0 {
        let prefix = task
            .project_id
            .as_deref()
            .and_then(|pid| {
                ctx.state
                    .projects
                    .iter()
                    .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
            })
            .map(|p| p.ticket_prefix.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("ROGER");
        return Some(format!("{prefix}-{}", task.ticket_number));
    }
    None
}

fn target_badge_label(
    ctx: &RenderCtx<'_>,
    proposal: &OrchThreadProposal,
    target_task: Option<&OrchTask>,
) -> String {
    if let Some(task) = target_task {
        if let Some(badge) = task_badge_label(ctx, task) {
            return badge;
        }
    }
    if let Some(key) = proposal
        .work_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return key.to_string();
    }
    "Thread".to_string()
}

fn target_status_display(ctx: &RenderCtx<'_>, task: &OrchTask) -> (&'static str, Color) {
    let tokens = ctx.tokens;
    if task.is_blocked() && task.status == OrchTaskStatus::Paused {
        return ("Blocked", tokens.warning);
    }
    let color = match task.status {
        OrchTaskStatus::Running | OrchTaskStatus::Testing | OrchTaskStatus::Shipping => {
            tokens.accent_color
        }
        OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed => tokens.success,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Paused => {
            tokens.warning
        }
        OrchTaskStatus::Failed => tokens.danger,
        OrchTaskStatus::Queued | OrchTaskStatus::Cancelled => tokens.text_muted,
    };
    (task.status.label(), color)
}

fn started_badge_label(ctx: &RenderCtx<'_>, proposal: &OrchThreadProposal) -> String {
    if let Some(task_id) = proposal.spawned_task_id.as_deref() {
        if let Some(task) = ctx.state.task_by_id(task_id) {
            if let Some(badge) = task_badge_label(ctx, task) {
                return badge;
            }
        }
    }
    if let Some(key) = proposal
        .work_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return key.to_string();
    }
    "Started".to_string()
}

fn resolve_project(ctx: &RenderCtx<'_>, project_id: Option<&str>) -> (String, Color) {
    let tokens = ctx.tokens;
    let Some(pid) = project_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != NO_REPO_PROJECT_ID)
    else {
        return ("No repo (Research)".to_string(), tokens.text_muted);
    };
    if let Some((_, name, color_hex)) = ctx
        .state
        .available_target_projects()
        .into_iter()
        .find(|(id, name, _)| id == pid || name.eq_ignore_ascii_case(pid))
    {
        let color = color_hex
            .as_deref()
            .and_then(|hex| Color::parse_css(hex).ok())
            .unwrap_or(tokens.text_muted);
        return (name, color);
    }
    (pid.to_string(), tokens.text_muted)
}

fn color_dot(color: Color) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
        .with_background(color)
        .with_radius(3.0)
}

fn dot_sep(ctx: &RenderCtx<'_>) -> Element {
    label("·", 10.5, FontWeight::Regular, ctx.tokens.text_muted)
}

fn error_line(ctx: &RenderCtx<'_>, proposal_id: &str, err: &str) -> Element {
    paragraph(err, 11.0, ctx.tokens.danger, 1.35)
        .with_test_id(format!("proposal-error-{proposal_id}"))
        .with_style(LayoutStyle::default().w_full().min_w(0.0))
}

fn truncate_preview(prompt: &str) -> Option<String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(PROMPT_PREVIEW_CHARS).collect();
    if chars.next().is_none() {
        Some(prefix)
    } else {
        Some(format!("{}…", prefix.trim_end()))
    }
}

fn selector_trigger(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    menu_id: &str,
    accessible_label: String,
    active: bool,
) -> Element {
    let tokens = ctx.tokens;
    let focused = ctx.is_focused(test_id);
    let border = if focused {
        tokens.focus_ring
    } else if active {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(accessible_label)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: menu_id.to_string(),
            anchor: AnchorTo::Node(test_id.to_string()),
        }))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(7.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0)
                .max_w(180.0)
                .clip(),
        )
        .with_background(if active {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(6.0)
}

fn compact_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    let mut el = button(
        test_id,
        text,
        variant,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    );
    el.style.height = Dim::Px(22.0);
    el.style.padding = Edges::xy(8.0, 0.0);
    el.style.gap = 4.0;
    el = el.with_radius(6.0);
    for child in &mut el.children {
        match &mut child.kind {
            ElementKind::Text { style, .. } => {
                style.size = 11.0;
                style.line_height = 14.0 / 11.0;
            }
            ElementKind::Icon { size, .. } => {
                *size = 12.0;
            }
            _ => {}
        }
    }
    el
}
