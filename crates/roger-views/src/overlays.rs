use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    ResolvedTokens, Role, Shadow, TextAlign,
    TextInputTarget, TextStyle, UiAction, UiCommand,
};
use roger_kit::{
    autonomy_toggle, divider, hstack, label, rich::MarkdownView, scroll_area, send_button, spacer,
    stick_to_end, Interaction,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_state::{
    build_side_chat_model_options, resolve_side_chat_model_display, AppState, SideChatModelGroup,
};

fn is_hovered(hovered_test_id: Option<&str>, test_id: &str) -> bool {
    hovered_test_id == Some(test_id)
}

fn pop_shadow(tokens: &ResolvedTokens) -> Shadow {
    Shadow {
        offset_x: 0.0,
        offset_y: 10.0,
        blur: 28.0,
        spread: 0.0,
        color: tokens.shadow_pop,
    }
}

fn dot(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}

fn icon_btn(
    test_id: &str,
    accessible_label: &str,
    icon: IconKind,
    icon_size: f32,
    action: UiAction,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(accessible_label)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            icon,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            icon_size,
        ));
    if hovered {
        el = el.with_background(tokens.bg_surface_hover);
    }
    el
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let s = hex.trim().strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color::from_rgba8(r, g, b, 0xff))
}

#[allow(clippy::too_many_arguments)]
fn build_slack_channel_row(
    test_id: &str,
    channel_name: &str,
    preview: &str,
    meta: &str,
    unread: bool,
    action: UiAction,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let dot_color = if unread {
        tokens.unread_dot
    } else {
        tokens.text_muted.with_alpha(0.5)
    };
    let name_weight = if unread {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };
    let name_color = if unread {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let meta_color = if unread {
        tokens.accent_text
    } else {
        tokens.text_muted
    };

    let top_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
        .child(label(channel_name, 12.0, name_weight, name_color))
        .child(spacer())
        .child(label(meta, 10.0, FontWeight::Medium, meta_color));

    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0).clip())
        .child(top_row)
        .child(label(
            preview,
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));

    let dot_wrap = Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .margin(Edges::new(5.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        )
        .child(dot(dot_color, 6.0));

    let mut row = Element::row(Role::ListItem)
        .with_test_id(test_id)
        .with_label(channel_name)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(8.0, 7.0))
                .gap(8.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot_wrap)
        .child(text_col);

    if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

pub fn build_slack_panel(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let count_str = if is_demo {
        "2".to_string()
    } else {
        format!("{}", state.slack_threads.len())
    };

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(40.0)
                .px(12.0)
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label("Slack", 12.0, FontWeight::SemiBold, tokens.text_strong))
        .child(label(count_str, 11.0, FontWeight::Regular, tokens.text_muted))
        .child(spacer())
        .child(icon_btn(
            "slack-panel-add",
            "Add Slack channel",
            IconKind::Plus,
            13.0,
            UiAction::ShowToast(
                "Connect another Slack channel in Settings → Integrations".into(),
            ),
            hovered_test_id,
            tokens,
        ))
        .child(icon_btn(
            "slack-panel-close",
            "Collapse Slack panel",
            IconKind::ChevronDown,
            13.0,
            UiAction::ToggleSlackPanel,
            hovered_test_id,
            tokens,
        ));

    let mut body = Element::column(Role::List)
        .with_label("Slack channels")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::all(8.0))
                .gap(4.0)
                .shrink(0.0),
        );

    if is_demo {
        body = body
            .child(build_slack_channel_row(
                "slack-channel-pfs",
                "#pixel-fruit-shop",
                "Discount code feedback from design",
                "2 new · 4m",
                true,
                UiAction::OpenInspector {
                    task_id: "otask_fruit_1".to_string(),
                    tab: InspectorTab::Activity,
                },
                hovered_test_id,
                tokens,
            ))
            .child(build_slack_channel_row(
                "slack-channel-releases",
                "#releases",
                "v0.1.0-alpha.1 verification thread",
                "No reply · 1h",
                false,
                UiAction::OpenInspector {
                    task_id: "otask_fruit_1".to_string(),
                    tab: InspectorTab::Activity,
                },
                hovered_test_id,
                tokens,
            ));
    } else if state.slack_threads.is_empty() {
        body = body.child(
            Element::column(Role::Region)
                .with_test_id("slack-panel-empty")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(8.0, 16.0))
                        .align(Align::Center),
                )
                .child(label(
                    "No active Slack threads",
                    11.5,
                    FontWeight::Medium,
                    tokens.text_muted,
                )),
        );
    } else {
        for thread in state.slack_threads.iter().take(10) {
            let tid = format!("slack-thread-{}", thread.id);
            let channel = if thread.channel_label.trim().is_empty() {
                "#slack"
            } else {
                thread.channel_label.as_str()
            };
            let subject = if thread.subject.trim().is_empty() {
                "Active thread"
            } else {
                thread.subject.as_str()
            };
            let meta = if thread.unread_count > 0 {
                format!("{} new", thread.unread_count)
            } else if let Some(wk) = thread.work_key.as_deref().filter(|s| !s.is_empty()) {
                wk.to_string()
            } else {
                "Synced".to_string()
            };
            let action = if let Some(task_id) = thread.task_id.clone().filter(|s| !s.is_empty()) {
                UiAction::OpenInspector {
                    task_id,
                    tab: InspectorTab::Activity,
                }
            } else {
                UiAction::ShowToast(format!("{channel}: {subject}"))
            };
            body = body.child(build_slack_channel_row(
                &tid,
                channel,
                subject,
                &meta,
                thread.unread_count > 0,
                action,
                hovered_test_id,
                tokens,
            ));
        }
    }

    Element::column(Role::Region)
        .with_test_id("slack-panel")
        .with_label("Slack")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tr(52.0, 16.0))
                .w(288.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(12.0)
        .with_shadow(pop_shadow(tokens))
        .child(header)
        .child(divider(tokens))
        .child(body)
}

/// Shared cross-repo handoff menu: choose a repository to start a linked Plan thread.
pub fn build_action_in_repo_popover(
    state: &AppState,
    source_task_id: &str,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    inset: AbsoluteInset,
    justify: Justify,
) -> Element {
    let projects = state.available_target_projects();
    let palette: [Color; 5] = [
        Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
        Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
        Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
        Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
        Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
    ];

    let mut popover = Element::column(Role::Dialog)
        .with_test_id("action-in-repo-popover")
        .with_label("Choose target repository")
        .with_style(
            LayoutStyle::column()
                .w(212.0)
                .padding(Edges::all(5.0))
                .gap(2.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(8.0)
        .with_shadow(pop_shadow(tokens))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(9.0).py(4.0))
                .child(label(
                    "ACTION IN REPO",
                    9.5,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                )),
        );

    for (idx, (pid, name, color_opt)) in projects.into_iter().enumerate() {
        let tid = format!("action-in-repo-opt-{pid}");
        let hovered = is_hovered(hovered_test_id, &tid);
        let dot_color = color_opt
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(palette[idx % palette.len()]);
        let mut row = Element::row(Role::Button)
            .with_test_id(tid)
            .with_label(name.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(28.0)
                    .px(9.0)
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .with_action(UiAction::ActionTaskInRepo {
                source_task_id: source_task_id.to_string(),
                project_id: pid,
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(dot(dot_color, 7.0))
            .child(label(name, 11.5, FontWeight::Regular, tokens.text_primary));
        if hovered {
            row = row.with_background(tokens.bg_selected);
        }
        popover = popover.child(row);
    }

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(inset)
                .justify(justify)
                .align(Align::Start),
        )
        .child(popover)
}

/// Target repository override popover for Read-only / Audit Review Cards.
pub fn build_audit_target_repo_popover(
    state: &AppState,
    selected_project_id: Option<&str>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let projects = state.available_target_projects();
    let palette: [Color; 5] = [
        Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
        Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
        Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
        Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
        Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
    ];

    let no_repo_selected = selected_project_id.is_none();
    let no_repo_hovered = is_hovered(hovered_test_id, "audit-target-repo-opt-none");
    let mut no_repo_row = Element::row(Role::Button)
        .with_test_id("audit-target-repo-opt-none")
        .with_label("No repo (Research)")
        .with_selected(no_repo_selected)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(28.0)
                .px(9.0)
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::SelectAuditTargetProject(None))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot(tokens.accent_text, 6.0))
        .child(label(
            "No repo (Research)",
            11.5,
            if no_repo_selected {
                FontWeight::Medium
            } else {
                FontWeight::Regular
            },
            if no_repo_selected {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ));
    if no_repo_selected || no_repo_hovered {
        no_repo_row = no_repo_row.with_background(tokens.bg_selected);
    }

    let mut popover = Element::column(Role::Dialog)
        .with_test_id("audit-target-repo-popover")
        .with_label("Select target repository")
        .with_style(
            LayoutStyle::column()
                .w(216.0)
                .padding(Edges::all(5.0))
                .gap(2.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(8.0)
        .with_shadow(pop_shadow(tokens))
        .child(no_repo_row);

    for (idx, (pid, name, color_opt)) in projects.into_iter().enumerate() {
        let tid = format!("audit-target-repo-opt-{pid}");
        let selected = selected_project_id == Some(pid.as_str())
            || selected_project_id == Some(name.as_str());
        let hovered = is_hovered(hovered_test_id, &tid);
        let dot_color = color_opt
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(palette[idx % palette.len()]);
        let mut row = Element::row(Role::Button)
            .with_test_id(tid)
            .with_label(name.clone())
            .with_selected(selected)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(28.0)
                    .px(9.0)
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .with_action(UiAction::SelectAuditTargetProject(Some(pid)))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(dot(dot_color, 6.0))
            .child(label(
                name,
                11.5,
                if selected {
                    FontWeight::Medium
                } else {
                    FontWeight::Regular
                },
                if selected {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
            ));
        if selected || hovered {
            row = row.with_background(tokens.bg_selected);
        }
        popover = popover.child(row);
    }

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset {
                    left: Some(22.0),
                    right: None,
                    top: None,
                    bottom: Some(58.0),
                })
                .align(Align::End),
        )
        .child(popover)
}

fn discuss_starter_chip(
    test_id: &str,
    prompt: &str,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(prompt)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(12.0, 6.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_composer
        })
        .with_border(Border::new(
            1.0,
            if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(999.0)
        .with_action(UiAction::AskDiscussPrompt(prompt.to_string()))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            prompt,
            11.5,
            FontWeight::Regular,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ))
}

pub fn build_decision_discuss_pane(
    state: &AppState,
    ui: &Interaction,
    question: &str,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let cards = state.deck_cards();
    let total = cards.len().max(1);
    let active_idx = if cards.is_empty() {
        0
    } else {
        state.selected_deck_index.min(cards.len() - 1)
    };
    let active_card = cards.get(active_idx);
    let task = active_card.and_then(|c| state.task_by_id(&c.task_id));
    let ticket = task
        .and_then(|t| t.work_key.as_deref())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| active_card.map(|c| format!("ROGER-{}", c.ticket_number)))
        .unwrap_or_else(|| "FRUIT-4".to_string());
    let title = task
        .map(|t| t.title.as_str())
        .or_else(|| active_card.map(|c| c.title.as_str()))
        .unwrap_or("Decision");
    let project = state
        .project_name_for(task.and_then(|t| t.project_id.as_deref()))
        .filter(|s| !s.is_empty());
    let model = task
        .map(|t| t.model.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let task_id = active_card
        .map(|c| c.task_id.clone())
        .unwrap_or_default();
    let card_auto = state.is_autonomous(&task_id);

    let mut head_line1 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .clip(),
        )
        .child(
            hstack(5.0)
                .child(dot(tokens.warning, 6.0))
                .child(label("Decision", 11.5, FontWeight::SemiBold, tokens.warning)),
        )
        .child(label(
            ticket,
            11.5,
            FontWeight::SemiBold,
            tokens.accent_text,
        ))
        .child(label(
            title,
            11.5,
            FontWeight::Medium,
            tokens.text_strong,
        ));
    if let Some(proj) = project.as_deref() {
        head_line1 = head_line1.child(label(proj, 11.5, FontWeight::Regular, tokens.text_muted));
    }

    let head_line2 = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0))
        .child(label(model, 11.5, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::Flag, tokens.text_muted, 10.5));

    let head_left = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
        .child(head_line1)
        .child(head_line2);

    let pos_el = Element::text(
        format!("{} / {}", active_idx + 1, total),
        TextStyle {
            font: FontKind::Mono,
            size: 11.5,
            weight: FontWeight::Regular,
            line_height: 1.3,
            color: tokens.text_muted,
            align: TextAlign::Right,
            wrap: false,
        },
    )
    .with_style(LayoutStyle::default().shrink(0.0));

    let head_right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(10.0).shrink(0.0))
        .child(autonomy_toggle(
            "card-autonomy-toggle",
            card_auto,
            UiAction::ToggleCardAutonomy(task_id),
            is_hovered(hovered_test_id, "card-autonomy-toggle"),
            tokens,
        ))
        .child(pos_el);

    let card_head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(head_left)
        .child(head_right);

    let back_hovered = is_hovered(hovered_test_id, "discuss-back-to-decision");
    let back_fg = if back_hovered {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let back_btn = Element::row(Role::Button)
        .with_test_id("discuss-back-to-decision")
        .with_label("Back to decision")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if back_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_composer
        })
        .with_border(Border::new(
            1.0,
            if back_hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(6.0)
        .with_action(UiAction::ToggleDecisionDiscuss)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label("←", 11.5, FontWeight::Medium, back_fg))
        .child(label(
            "Back to decision",
            11.5,
            FontWeight::Medium,
            back_fg,
        ));

    let scope_pill = Element::row(Role::Badge)
        .with_label("Decision · Read-only")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 2.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_selected)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(label(
            "Decision · Read-only",
            10.5,
            FontWeight::Medium,
            tokens.text_muted,
        ));

    let active_chat = state.active_standalone_chat();
    let archived_chats = state.archived_standalone_chats();
    let active_chat_id = active_chat.map(|c| c.id.clone()).unwrap_or_default();
    let model_override = active_chat
        .and_then(|c| c.model_override.as_deref())
        .unwrap_or("")
        .to_string();
    let fast_model_label = state
        .settings
        .as_ref()
        .map(|s| s.orchestration_sub_model.trim())
        .filter(|s| !s.is_empty())
        .map(roger_state::format_model_label)
        .unwrap_or_default();
    let has_fast_model = !fast_model_label.is_empty();
    let model_options = build_side_chat_model_options(
        &state.agents,
        model,
        &fast_model_label,
        has_fast_model,
        &model_override,
    );
    let model_display = resolve_side_chat_model_display(
        &model_override,
        &model_options,
        model,
        &fast_model_label,
    );

    let mut sub_bar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .child(back_btn)
        .child(label(
            "Decision Chat",
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(scope_pill)
        .child(spacer());

    if !archived_chats.is_empty() {
        let arch_hovered = is_hovered(hovered_test_id, "side-chat-archived-btn");
        let arch_btn = Element::row(Role::Button)
            .with_test_id("side-chat-archived-btn")
            .with_label(format!("Archived chats ({})", archived_chats.len()))
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(7.0)
                    .gap(4.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(if state.archived_chats_popover_open || arch_hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_border(Border::new(
                1.0,
                if state.archived_chats_popover_open || arch_hovered {
                    tokens.border_medium
                } else {
                    tokens.border_subtle
                },
            ))
            .with_radius(6.0)
            .with_action(UiAction::ToggleArchivedChatsPopover)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Layers, tokens.text_muted, 11.0))
            .child(label(
                format!("Archived ({})", archived_chats.len()),
                10.5,
                FontWeight::Medium,
                if state.archived_chats_popover_open || arch_hovered {
                    tokens.text_strong
                } else {
                    tokens.text_muted
                },
            ));
        sub_bar = sub_bar.child(arch_btn);
    }

    if !active_chat_id.is_empty() {
        sub_bar = sub_bar.child(icon_btn(
            "side-chat-archive-btn",
            "Archive chat",
            IconKind::Layers,
            12.0,
            UiAction::ArchiveStandaloneChat(active_chat_id.clone()),
            hovered_test_id,
            tokens,
        ));
    }

    let show_opts_hovered = is_hovered(hovered_test_id, "discuss-show-options");
    let mut show_options_btn = Element::row(Role::Button)
        .with_test_id("discuss-show-options")
        .with_label("Show options")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 3.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleDecisionDiscuss)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            "Show options",
            11.5,
            FontWeight::Medium,
            if show_opts_hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ));
    if show_opts_hovered {
        show_options_btn = show_options_btn.with_background(tokens.bg_surface_hover);
    }

    let top_bar_left = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .align(Align::Center)
                .gap(6.0)
                .clip(),
        )
        .child(Element::icon(
            IconKind::ChevronRight,
            tokens.text_muted,
            10.5,
        ))
        .child(label(
            "Question:",
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(label(
            question,
            11.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));

    let top_bar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 9.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .child(top_bar_left)
        .child(show_options_btn);

    let combined_messages = &state.discuss_messages;

    let thread_id = format!("chat:{}", state.discussion_key().unwrap_or_default());
    let body = if combined_messages.is_empty() {
        let heading = Element::text(
            "Discuss Decision without leaving this card",
            TextStyle {
                font: FontKind::Sans,
                size: 17.0,
                weight: FontWeight::SemiBold,
                line_height: 1.32,
                color: tokens.text_strong,
                align: TextAlign::Center,
                wrap: true,
            },
        )
        .with_role(Role::Heading);

        let subtext = Element::container(Role::Region)
            .with_style(LayoutStyle::column().w_full().max_w(480.0))
            .child(Element::text(
                "Ask trade-off questions or verify repository details read-only. This never edits files or resolves the decision until you apply an outcome.",
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.0,
                    weight: FontWeight::Regular,
                    line_height: 1.48,
                    color: tokens.text_secondary,
                    align: TextAlign::Center,
                    wrap: true,
                },
            ));

        let starter_row_2 = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .gap(8.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(discuss_starter_chip(
                "discuss-starter-1",
                "Verify the relevant details in the codebase read-only",
                hovered_test_id,
                tokens,
            ))
            .child(discuss_starter_chip(
                "discuss-starter-2",
                "Are there any edge cases I should watch out for?",
                hovered_test_id,
                tokens,
            ));

        let starters = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .margin(Edges::new(6.0, 0.0, 0.0, 0.0))
                    .gap(8.0)
                    .align(Align::Center),
            )
            .child(discuss_starter_chip(
                "discuss-starter-0",
                "Compare the main trade-offs between these options",
                hovered_test_id,
                tokens,
            ))
            .child(starter_row_2);

        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 34.0))
                    .gap(12.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(1.0)
                    .min_h(0.0),
            )
            .child(heading)
            .child(subtext)
            .child(starters)
    } else {
        let sent = combined_messages.iter().filter(|(r, _)| r == "user").count();
        let mut thread = stick_to_end(scroll_area(ui, &thread_id, tokens), ui, sent.to_string())
            .with_role(Role::List)
            .with_label("Discuss messages")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 18.0))
                    .gap(10.0)
                    .shrink(1.0)
                    .min_h(0.0)
                    .clip(),
            );

        for (idx, (role, msg)) in combined_messages.iter().enumerate() {
            let msg_id = format!("discuss-msg-{idx}");
            let body = MarkdownView {
                size: 13.0,
                line_height: 1.48,
                gap: 8.0,
                ..MarkdownView::new(&msg_id)
            };
            if role == "user" {
                let bubble = Element::column(Role::ListItem)
                    .with_test_id(msg_id.as_str())
                    .with_label(msg.clone())
                    .with_style(
                        LayoutStyle::column()
                            .max_w(480.0)
                            .padding(Edges::xy(12.0, 8.0))
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_composer)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(10.0)
                    .child(body.view(msg, tokens));

                thread = thread.child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().justify(Justify::End).shrink(0.0))
                        .child(bubble),
                );
            } else {
                let readonly_pill = Element::row(Role::Badge)
                    .with_label("Checked repo read-only")
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(7.0, 2.0))
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(tokens.accent_soft)
                    .with_border(Border::new(1.0, tokens.accent_border))
                    .with_radius(999.0)
                    .child(Element::icon(IconKind::Lock, tokens.accent_text, 9.5))
                    .child(label(
                        "Checked repo read-only",
                        10.0,
                        FontWeight::Medium,
                        tokens.accent_text,
                    ));

                let hint_id = format!("discuss-hint-options-{idx}");
                let hint_hovered = is_hovered(hovered_test_id, &hint_id);
                let hint_btn = Element::row(Role::Button)
                    .with_test_id(hint_id)
                    .with_label("Show options")
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(5.0, 2.0))
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_radius(5.0)
                    .with_action(UiAction::ToggleDecisionDiscuss)
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .child(label(
                        "Show options",
                        10.5,
                        FontWeight::Medium,
                        if hint_hovered {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        },
                    ));

                let meta_row = hstack(8.0)
                    .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
                    .child(readonly_pill)
                    .child(spacer())
                    .child(hint_btn);

                let card = Element::column(Role::ListItem)
                    .with_test_id(msg_id.as_str())
                    .with_label(msg.clone())
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .max_w(540.0)
                            .padding(Edges::xy(14.0, 10.0))
                            .gap(6.0)
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_elevated)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(10.0)
                    .child(meta_row)
                    .child(body.streaming(msg, tokens));

                thread = thread.child(card);
            }
        }

        thread
    };

    let discuss_focused = state.active_input == TextInputTarget::Discuss;
    let can_send = !state.discuss_input_text.trim().is_empty();
    let placeholder = "Ask about Decision or verify repo details read-only...";
    let caret = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(2.0).h(15.0).shrink(0.0))
        .with_background(tokens.accent_color)
        .with_radius(1.0);

    let mut input_content = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .grow(1.0)
            .min_w(0.0)
            .align(Align::Center)
            .gap(2.0)
            .clip(),
    );
    if state.discuss_input_text.is_empty() {
        if discuss_focused {
            input_content = input_content.child(caret);
        }
        input_content = input_content.child(label(
            placeholder,
            13.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    } else {
        input_content = input_content.child(label(
            state.discuss_input_text.as_str(),
            13.0,
            FontWeight::Regular,
            tokens.text_primary,
        ));
        if discuss_focused {
            input_content = input_content.child(caret);
        }
    }

    let composer_box = Element::row(Role::TextBox)
        .with_test_id("discuss-composer")
        .accepts_files()
        .with_label(placeholder)
        .with_value(state.discuss_input_text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(42.0)
                .px(12.0)
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if discuss_focused {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(10.0)
        .with_action(UiAction::FocusInput(TextInputTarget::Discuss))
        .with_focusable(true)
        .with_focused(discuss_focused)
        .with_cursor(CursorKind::Text)
        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 13.0))
        .child(input_content)
        .child(
            send_button(
                "discuss-send",
                can_send,
                false,
                26.0,
                UiAction::SubmitActiveInput,
                is_hovered(hovered_test_id, "discuss-send"),
                tokens,
            )
            .with_disabled(!can_send),
        );

    let picker_hovered = is_hovered(hovered_test_id, "side-chat-model-trigger");
    let mut model_trigger = Element::row(Role::Button)
        .with_test_id("side-chat-model-trigger")
        .with_label(model_display.title.clone())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(7.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if state.side_chat_model_picker_open || picker_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(6.0)
        .with_action(UiAction::ToggleSideChatModelPicker)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            model_display.label.clone(),
            11.0,
            FontWeight::Medium,
            if state.side_chat_model_picker_open || picker_hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ));
    if let Some(ref tag) = model_display.tag {
        model_trigger = model_trigger.child(label(
            tag.clone(),
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    model_trigger = model_trigger.child(Element::icon(
        IconKind::ChevronDown,
        tokens.text_muted,
        11.0,
    ));

    let composer_meta = Element::row(Role::Region)
        .with_test_id("side-chat-composer-meta")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(model_trigger);

    let mut composer_wrap = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(10.0, 22.0, 10.0, 22.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .child(composer_box)
        .child(composer_meta);

    if ui.scroll.get(&thread_id).is_some_and(|s| s.show_jump_to_end()) {
        let jump_hovered = is_hovered(hovered_test_id, "chat-jump-to-bottom");
        let jump_pill = Element::row(Role::Button)
            .with_test_id("chat-jump-to-bottom")
            .with_label("Jump to latest")
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(10.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(if jump_hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_elevated
            })
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(999.0)
            .with_action(UiAction::Ui(UiCommand::ScrollToEnd { id: thread_id }))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::ChevronDown, tokens.text_primary, 11.0))
            .child(label(
                "Jump to latest",
                10.5,
                FontWeight::Medium,
                tokens.text_primary,
            ));
        composer_wrap = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .justify(Justify::Center)
                            .padding(Edges::new(4.0, 0.0, 4.0, 0.0)),
                    )
                    .child(jump_pill),
            )
            .child(composer_wrap);
    }

    let mut pane = Element::column(Role::Region)
        .with_test_id("decision-discuss-pane")
        .with_label("Discuss Decision")
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0))
        .child(card_head)
        .child(divider(tokens))
        .child(sub_bar)
        .child(divider(tokens))
        .child(top_bar)
        .child(divider(tokens))
        .child(body)
        .child(divider(tokens))
        .child(composer_wrap);

    if state.archived_chats_popover_open && !archived_chats.is_empty() {
        let mut pop = Element::column(Role::Dialog)
            .with_test_id("archived-chats-popover")
            .with_label("Archived chats")
            .with_style(
                LayoutStyle::column()
                    .pos_absolute(AbsoluteInset::tr(96.0, 22.0))
                    .w(280.0)
                    .padding(Edges::all(6.0))
                    .gap(4.0)
                    .clip(),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(10.0)
            .with_shadow(pop_shadow(tokens))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 4.0)))
                    .child(label(
                        "ARCHIVED CHATS",
                        10.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    )),
            );
        for chat in &archived_chats {
            let title_text = if chat.title.is_empty() {
                "Untitled chat"
            } else {
                chat.title.as_str()
            };
            let msg_count = chat.messages.len();
            let sub = if msg_count == 1 {
                "1 message".to_string()
            } else {
                format!("{msg_count} messages")
            };
            let row = Element::row(Role::Region)
                .with_test_id(format!("archived-chat-row-{}", chat.id))
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .gap(8.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween),
                )
                .with_radius(6.0)
                .child(
                    Element::column(Role::Region)
                        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
                        .child(label(
                            title_text,
                            11.5,
                            FontWeight::Medium,
                            tokens.text_primary,
                        ))
                        .child(label(sub, 10.0, FontWeight::Regular, tokens.text_muted)),
                )
                .child(
                    hstack(2.0)
                        .child(icon_btn(
                            &format!("archived-restore-{}", chat.id),
                            &format!("Restore {title_text}"),
                            IconKind::RotateCcw,
                            11.0,
                            UiAction::RestoreStandaloneChat(chat.id.clone()),
                            hovered_test_id,
                            tokens,
                        ))
                        .child(icon_btn(
                            &format!("archived-delete-{}", chat.id),
                            &format!("Delete {title_text}"),
                            IconKind::X,
                            11.0,
                            UiAction::DiscardStandaloneChat(chat.id.clone()),
                            hovered_test_id,
                            tokens,
                        )),
                );
            pop = pop.child(row);
        }
        pane = pane.child(pop);
    }

    if state.side_chat_model_picker_open {
        let mut menu = Element::column(Role::Dialog)
            .with_test_id("side-chat-model-popover")
            .with_label("Choose model")
            .with_style(
                LayoutStyle::column()
                    .pos_absolute(AbsoluteInset::bl(44.0, 22.0))
                    .w(280.0)
                    .padding(Edges::all(6.0))
                    .gap(2.0)
                    .clip(),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(10.0)
            .with_shadow(pop_shadow(tokens));

        let mut first_group = true;
        for group_key in SideChatModelGroup::ORDER {
            let group_items: Vec<_> = model_options
                .iter()
                .filter(|o| o.group == group_key)
                .collect();
            if group_items.is_empty() {
                continue;
            }
            if !first_group {
                menu = menu.child(divider(tokens));
            }
            first_group = false;
            if group_key != SideChatModelGroup::Presets {
                menu = menu.child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 3.0)))
                        .child(label(
                            group_key.label().to_ascii_uppercase(),
                            9.5,
                            FontWeight::SemiBold,
                            tokens.text_muted,
                        )),
                );
            }
            for opt in group_items {
                let selected = opt.value.eq_ignore_ascii_case(model_override.trim());
                let opt_id = if opt.value.is_empty() {
                    "side-chat-model-opt-default".to_string()
                } else {
                    format!("side-chat-model-opt-{}", opt.value)
                };
                let hovered = is_hovered(hovered_test_id, &opt_id);
                let next_val = (!opt.value.is_empty()).then(|| opt.value.clone());
                let mut text_col = Element::column(Role::Region)
                    .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0))
                    .child(label(
                        opt.label.clone(),
                        11.5,
                        if selected {
                            FontWeight::SemiBold
                        } else {
                            FontWeight::Regular
                        },
                        if hovered || selected {
                            tokens.text_strong
                        } else {
                            tokens.text_primary
                        },
                    ));
                if let Some(ref sub) = opt.subtitle {
                    text_col = text_col.child(label(
                        sub.clone(),
                        10.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    ));
                }
                let mut item = Element::row(Role::Button)
                    .with_test_id(opt_id)
                    .with_label(opt.label.clone())
                    .with_selected(selected)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(8.0, 6.0))
                            .gap(8.0)
                            .align(Align::Center)
                            .justify(Justify::SpaceBetween),
                    )
                    .with_radius(6.0)
                    .with_action(UiAction::SetStandaloneChatModel {
                        chat_id: active_chat_id.clone(),
                        model_override: next_val,
                    })
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .child(text_col);
                if hovered {
                    item = item.with_background(tokens.bg_surface_hover);
                }
                if selected {
                    item = item.child(Element::icon(IconKind::Check, tokens.accent_color, 12.0));
                }
                menu = menu.child(item);
            }
        }
        pane = pane.child(menu);
    }

    pane
}

pub fn build_indexed_repos_popover(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let planet_colors: [Color; 5] = [
        Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
        Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
        Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
        Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
        Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
    ];

    let entries: Vec<(String, String, Color)> = if !state.projects.is_empty() {
        state
            .projects
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, proj)| {
                let meta = state
                    .repo_index_for_project(Some(&proj.id))
                    .or_else(|| state.repo_index_for_project(Some(&proj.name)))
                    .map(|r| format!("{} domains · {}f", r.domains.len(), r.total_files))
                    .unwrap_or_else(|| "Not indexed".to_string());
                let color =
                    parse_hex_color(&proj.color).unwrap_or(planet_colors[idx % planet_colors.len()]);
                (proj.name.clone(), meta, color)
            })
            .collect()
    } else if state.connection.is_demo() {
        let planet_names = roger_core::orbit::PLANET_NAMES;
        let planet_domains: [&str; 5] = [
            "5 domains",
            "4 domains",
            "3 domains",
            "3 domains",
            "2 domains",
        ];
        planet_names
            .iter()
            .enumerate()
            .map(|(idx, name)| {
                (
                    (*name).to_string(),
                    planet_domains[idx % planet_domains.len()].to_string(),
                    planet_colors[idx % planet_colors.len()],
                )
            })
            .collect()
    } else {
        Vec::new()
    };

    let repo_count_label = if entries.len() == 1 {
        "1 repo".to_string()
    } else {
        format!("{} repos", entries.len())
    };

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(8.0)
                .py(4.0)
                .align(Align::Center)
                .gap(6.0),
        )
        .child(label(
            "INDEXED REPOS",
            9.5,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(label(
            repo_count_label,
            10.0,
            FontWeight::Medium,
            tokens.text_muted,
        ));

    let mut list = Element::column(Role::List)
        .with_style(LayoutStyle::column().w_full().gap(2.0));

    let whole_active = state.orbit_focused_planet.is_none();
    let whole_hovered = is_hovered(hovered_test_id, "indexed-repo-all");
    let mut whole_row = Element::row(Role::Button)
        .with_test_id("indexed-repo-all")
        .with_label("Whole system")
        .with_selected(whole_active)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_radius(6.0)
        .with_action(UiAction::FocusOrbitPlanet(None))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot(tokens.accent_text, 6.0))
        .child(label(
            "Whole system",
            11.5,
            if whole_active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            if whole_active {
                tokens.accent_text
            } else {
                tokens.text_primary
            },
        ))
        .child(spacer());
    if whole_active {
        whole_row = whole_row
            .with_background(tokens.accent_soft)
            .child(Element::icon(IconKind::Check, tokens.accent_text, 11.0));
    } else if whole_hovered {
        whole_row = whole_row.with_background(tokens.bg_surface_hover);
    }
    list = list.child(whole_row);

    if entries.is_empty() {
        list = list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(8.0).py(8.0))
                .child(label(
                    "No indexed repositories yet",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }

    for (idx, (name, domain_meta, dot_color)) in entries.iter().enumerate() {
        let test_id = format!("indexed-repo-{idx}");
        let active = state.orbit_focused_planet == Some(idx);
        let hovered = is_hovered(hovered_test_id, &test_id);
        let mut row = Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(name.clone())
            .with_selected(active)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(30.0)
                    .px(8.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_radius(6.0)
            .with_action(UiAction::FocusOrbitPlanet(Some(idx)))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(dot(*dot_color, 6.0))
            .child(label(
                name.as_str(),
                11.5,
                if active {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                if active {
                    tokens.accent_text
                } else {
                    tokens.text_primary
                },
            ))
            .child(spacer())
            .child(label(
                domain_meta.as_str(),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        if active {
            row = row.with_background(tokens.accent_soft);
        } else if hovered {
            row = row.with_background(tokens.bg_surface_hover);
        }
        list = list.child(row);
    }

    Element::column(Role::Dialog)
        .with_test_id("orbit-repos-popover")
        .with_label("Indexed repositories")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tr(46.0, 16.0))
                .w(248.0)
                .padding(Edges::all(8.0))
                .gap(4.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(10.0)
        .with_shadow(pop_shadow(tokens))
        .child(header)
        .child(divider(tokens))
        .child(list)
}
