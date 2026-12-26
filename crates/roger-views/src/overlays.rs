use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, InspectorTab, ResolvedTokens, Role,
    Shadow, UiAction,
};
use roger_kit::{divider, label, spacer};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_state::AppState;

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
