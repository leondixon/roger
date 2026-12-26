use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    PerfDisplayStyle, Rect, ResolvedTokens, Role, SettingsSection, Shadow, TextAlign,
    TextInputTarget, TextStyle, UiAction, UiCommand,
};
use roger_kit::{
    autonomy_toggle, divider, hstack, label, rich::MarkdownView, scroll_area, send_button, spacer,
    stick_to_end, switch_sm, Interaction,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::NO_REPO_PROJECT_ID;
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

fn micro_badge(text: &str, fg: Color, bg: Color) -> Element {
    Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(4.5, 1.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(999.0)
        .child(label(text, 9.0, FontWeight::Medium, fg))
}

fn needs_card_tag(tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(3.0).shrink(0.0))
        .child(dot(tokens.warning, 4.0))
        .child(label("Needs card", 9.0, FontWeight::Medium, tokens.warning))
}

struct LinearIssueSpec<'a> {
    test_id: &'a str,
    task_id: &'a str,
    icon: IconKind,
    icon_color: Color,
    title: &'a str,
    key: &'a str,
    priority: &'a str,
    priority_color: Color,
    relation: &'a str,
    relation_fg: Color,
    relation_bg: Color,
    initiative: &'a str,
    project: &'a str,
}

fn build_linear_issue_row(
    spec: &LinearIssueSpec<'_>,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, spec.test_id);

    let meta_line = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(4.0)
                .clip(),
        )
        .child(label(
            spec.key,
            9.0,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(label(
            spec.priority,
            9.0,
            FontWeight::Medium,
            spec.priority_color,
        ))
        .child(micro_badge(spec.relation, spec.relation_fg, spec.relation_bg))
        .child(needs_card_tag(tokens));

    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
        .child(label(
            spec.title,
            11.5,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ))
        .child(meta_line);

    let icon_wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(15.0)
                .h(16.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(spec.icon, spec.icon_color, 13.0));

    let mut row = Element::row(Role::ListItem)
        .with_test_id(spec.test_id)
        .with_label(format!("{} {}", spec.key, spec.title))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(6.0, 5.0))
                .gap(6.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::OpenInspector {
            task_id: spec.task_id.to_string(),
            tab: InspectorTab::Activity,
        })
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(icon_wrap)
        .child(text_col);

    if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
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

fn build_live_linear_issue_row(
    state: &AppState,
    issue: &roger_protocol::LinearAssignedIssue,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let test_id = format!("linear-issue-{}", issue.identifier.to_ascii_lowercase());
    let hovered = is_hovered(hovered_test_id, &test_id);
    let state_type_lower = issue.state.state_type.to_ascii_lowercase();
    let state_name_lower = issue.state.name.to_ascii_lowercase();
    let (icon, icon_color) = if state_name_lower.contains("review") || state_type_lower == "started"
    {
        (IconKind::TicketInReview, tokens.accent_text)
    } else if state_type_lower == "backlog" {
        (IconKind::TicketBacklog, tokens.text_muted)
    } else {
        (IconKind::TicketTodo, tokens.text_muted)
    };
    let priority_text = if issue.priority_label.is_empty() {
        "No priority"
    } else {
        issue.priority_label.as_str()
    };
    let priority_color = match issue.priority {
        1 => tokens.danger,
        2 => tokens.spark,
        3 => tokens.text_secondary,
        _ => tokens.text_muted,
    };

    let linked_task_id = state
        .tasks
        .iter()
        .find(|t| {
            t.work_key
                .as_deref()
                .is_some_and(|wk| wk.eq_ignore_ascii_case(&issue.identifier))
        })
        .map(|t| t.id.clone());
    let action = match linked_task_id {
        Some(task_id) => UiAction::OpenInspector {
            task_id,
            tab: InspectorTab::Activity,
        },
        None => UiAction::ShowToast(format!("{} — {}", issue.identifier, issue.title)),
    };

    let mut meta_line = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(4.0)
                .clip(),
        )
        .child(label(
            &issue.identifier,
            9.0,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(label(
            priority_text,
            9.0,
            FontWeight::Medium,
            priority_color,
        ));

    if let Some(proj) = issue.project.as_ref().filter(|p| !p.name.is_empty()) {
        meta_line = meta_line.child(micro_badge(
            &proj.name,
            tokens.accent_text,
            tokens.accent_soft,
        ));
    } else if let Some(lbl) = issue.labels.first() {
        meta_line = meta_line.child(micro_badge(lbl, tokens.text_secondary, tokens.bg_elevated));
    }

    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
        .child(label(
            &issue.title,
            11.5,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ))
        .child(meta_line);

    let icon_wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(15.0)
                .h(16.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(icon, icon_color, 13.0));

    let mut row = Element::row(Role::ListItem)
        .with_test_id(test_id)
        .with_label(format!("{} {}", issue.identifier, issue.title))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(6.0, 5.0))
                .gap(6.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(icon_wrap)
        .child(text_col);

    if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

pub fn build_linear_pane(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let ready_only = state.linear_ready_only;

    if !is_demo {
        let filtered: Vec<&roger_protocol::LinearAssignedIssue> = state
            .linear_issues
            .iter()
            .filter(|issue| {
                let init_ok = state.linear_initiative_filter.as_deref().is_none_or(|f| {
                    issue
                        .project
                        .as_ref()
                        .is_some_and(|p| p.initiatives.iter().any(|i| i.name == f))
                });
                let proj_ok = state.linear_project_filter.as_deref().is_none_or(|f| {
                    issue.project.as_ref().is_some_and(|p| p.name == f)
                });
                let ready_ok = !ready_only
                    || !issue
                        .labels
                        .iter()
                        .any(|l| l.to_ascii_lowercase().contains("blocked"));
                init_ok && proj_ok && ready_ok
            })
            .collect();

        let mut started_issues = Vec::new();
        let mut todo_issues = Vec::new();
        for issue in &filtered {
            let st_type = issue.state.state_type.to_ascii_lowercase();
            let st_name = issue.state.name.to_ascii_lowercase();
            if st_type == "started" || st_name.contains("review") || st_name.contains("progress") {
                started_issues.push(*issue);
            } else {
                todo_issues.push(*issue);
            }
        }
        let total_count = filtered.len();

        let header_row_1 = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(4.0)
                    .align(Align::Center)
                    .gap(6.0)
                    .shrink(0.0),
            )
            .child(label(
                "Linear",
                11.5,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(label(
                format!("{total_count}"),
                10.5,
                FontWeight::Regular,
                tokens.text_muted,
            ))
            .child(spacer())
            .child(icon_btn(
                "linear-pane-refresh",
                "Refresh Linear issues",
                IconKind::Refresh,
                11.0,
                UiAction::ShowToast("Linear issues synced".into()),
                hovered_test_id,
                tokens,
            ))
            .child(icon_btn(
                "linear-pane-close",
                "Collapse Linear pane",
                IconKind::ChevronDown,
                12.0,
                UiAction::ToggleLinearPane,
                hovered_test_id,
                tokens,
            ));

        let ready_hovered = is_hovered(hovered_test_id, "linear-ready-filter");
        let (ready_bg, ready_border, ready_fg) = if ready_only {
            (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
        } else if ready_hovered {
            (
                tokens.bg_surface_hover,
                tokens.border_medium,
                tokens.text_primary,
            )
        } else {
            (
                Color::TRANSPARENT,
                tokens.border_subtle,
                tokens.text_secondary,
            )
        };
        let mut ready_pill = Element::row(Role::Switch)
            .with_test_id("linear-ready-filter")
            .with_label("Ready")
            .with_selected(ready_only)
            .with_checked(Some(ready_only))
            .with_style(
                LayoutStyle::row()
                    .h(20.0)
                    .px(7.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, ready_border))
            .with_radius(999.0)
            .with_action(UiAction::ToggleLinearReadyFilter)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(label("Ready", 10.0, FontWeight::Medium, ready_fg));
        if ready_bg.a > 0.0 {
            ready_pill = ready_pill.with_background(ready_bg);
        }

        let active_filter_count = usize::from(state.linear_assignee_filter != "assigned")
            + usize::from(state.linear_initiative_filter.is_some())
            + usize::from(state.linear_project_filter.is_some());
        let has_custom_filter = active_filter_count > 0;
        let filter_active = state.linear_filter_menu_open || has_custom_filter;
        let filter_hovered = is_hovered(hovered_test_id, "linear-filter-btn");
        let (filter_bg, filter_border, filter_fg) = if filter_active {
            (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
        } else if filter_hovered {
            (
                tokens.bg_surface_hover,
                tokens.border_medium,
                tokens.text_primary,
            )
        } else {
            (
                Color::TRANSPARENT,
                tokens.border_subtle,
                tokens.text_secondary,
            )
        };
        let filter_btn_text = if has_custom_filter {
            format!("Filter ({active_filter_count})")
        } else {
            "Filter".to_string()
        };
        let mut filter_pill = Element::row(Role::Button)
            .with_test_id("linear-filter-btn")
            .with_label("Filter")
            .with_selected(filter_active)
            .with_style(
                LayoutStyle::row()
                    .h(20.0)
                    .px(7.0)
                    .gap(4.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, filter_border))
            .with_radius(999.0)
            .with_action(UiAction::ToggleLinearFilterMenu)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Filter, filter_fg, 10.0))
            .child(label(filter_btn_text, 10.0, FontWeight::Medium, filter_fg));
        if filter_bg.a > 0.0 {
            filter_pill = filter_pill.with_background(filter_bg);
        }

        let header_row_2 = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(4.0)
                    .align(Align::Center)
                    .gap(5.0)
                    .shrink(0.0),
            )
            .child(ready_pill)
            .child(filter_pill)
            .child(spacer())
            .child(label(
                "synced",
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));

        let mut pane = Element::column(Role::Region)
            .with_test_id("linear-pane")
            .with_label("Linear issues")
            .with_style(
                LayoutStyle::column()
                    .pos_absolute(AbsoluteInset::bl(54.0, 16.0))
                    .w(288.0)
                    .padding(Edges::all(10.0))
                    .gap(8.0)
                    .clip(),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(12.0)
            .with_shadow(pop_shadow(tokens))
            .child(header_row_1)
            .child(header_row_2);

        if filtered.is_empty() {
            pane = pane.child(
                Element::column(Role::Region)
                    .with_test_id("linear-pane-empty")
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(8.0, 16.0))
                            .align(Align::Center)
                            .gap(4.0),
                    )
                    .child(label(
                        "No assigned Linear issues loaded",
                        11.5,
                        FontWeight::Medium,
                        tokens.text_muted,
                    )),
            );
        } else {
            if !started_issues.is_empty() {
                let mut group = Element::column(Role::List)
                    .with_label("Active Linear issues")
                    .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w_full()
                                    .px(4.0)
                                    .align(Align::Center)
                                    .gap(5.0)
                                    .shrink(0.0),
                            )
                            .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 9.5))
                            .child(Element::icon(
                                IconKind::TicketInReview,
                                tokens.accent_text,
                                13.0,
                            ))
                            .child(label(
                                "In progress",
                                11.0,
                                FontWeight::Medium,
                                tokens.accent_text,
                            ))
                            .child(spacer())
                            .child(label(
                                format!("{}", started_issues.len()),
                                10.5,
                                FontWeight::Regular,
                                tokens.text_muted,
                            )),
                    );
                for issue in started_issues.iter().take(6) {
                    group = group.child(build_live_linear_issue_row(
                        state,
                        issue,
                        hovered_test_id,
                        tokens,
                    ));
                }
                pane = pane.child(group);
            }
            if !todo_issues.is_empty() {
                let mut group = Element::column(Role::List)
                    .with_label("Todo Linear issues")
                    .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w_full()
                                    .px(4.0)
                                    .align(Align::Center)
                                    .gap(5.0)
                                    .shrink(0.0),
                            )
                            .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 9.5))
                            .child(Element::icon(
                                IconKind::TicketTodo,
                                tokens.text_muted,
                                13.0,
                            ))
                            .child(label(
                                "Todo",
                                11.0,
                                FontWeight::Medium,
                                tokens.text_secondary,
                            ))
                            .child(spacer())
                            .child(label(
                                format!("{}", todo_issues.len()),
                                10.5,
                                FontWeight::Regular,
                                tokens.text_muted,
                            )),
                    );
                for issue in todo_issues.iter().take(6) {
                    group = group.child(build_live_linear_issue_row(
                        state,
                        issue,
                        hovered_test_id,
                        tokens,
                    ));
                }
                pane = pane.child(group);
            }
        }
        return pane;
    }

    let fruit_1 = LinearIssueSpec {
        test_id: "linear-issue-fruit-1",
        task_id: "otask_fruit_1",
        icon: IconKind::TicketInReview,
        icon_color: tokens.accent_text,
        title: "Discount codes at checkout",
        key: "FRUIT-1",
        priority: "High",
        priority_color: tokens.spark,
        relation: "blocks 1",
        relation_fg: tokens.success,
        relation_bg: tokens.success.with_alpha(0.14),
        initiative: "Sell more fruit",
        project: "Winter shop",
    };

    let fruit_2 = LinearIssueSpec {
        test_id: "linear-issue-fruit-2",
        task_id: "otask_fruit_2",
        icon: IconKind::TicketInReview,
        icon_color: tokens.accent_text,
        title: "Seasonal banner on the home page",
        key: "FRUIT-2",
        priority: "Medium",
        priority_color: tokens.text_secondary,
        relation: "blocked by FRUIT-1",
        relation_fg: tokens.spark,
        relation_bg: tokens.spark.with_alpha(0.14),
        initiative: "Sell more fruit",
        project: "Winter shop",
    };

    let fruit_4 = LinearIssueSpec {
        test_id: "linear-issue-fruit-4",
        task_id: "otask_fruit_4",
        icon: IconKind::TicketTodo,
        icon_color: tokens.text_muted,
        title: "Cart forgets items after a reload",
        key: "FRUIT-4",
        priority: "Urgent",
        priority_color: tokens.danger,
        relation: "related",
        relation_fg: tokens.accent_text,
        relation_bg: tokens.accent_soft,
        initiative: "Sell more fruit",
        project: "Winter shop",
    };

    let matches_facets = |spec: &LinearIssueSpec<'_>| {
        let init_ok = state
            .linear_initiative_filter
            .as_deref()
            .is_none_or(|f| spec.initiative == f);
        let proj_ok = state
            .linear_project_filter
            .as_deref()
            .is_none_or(|f| spec.project == f);
        init_ok && proj_ok
    };

    let mut in_review_issues: Vec<&LinearIssueSpec<'_>> = Vec::new();
    if matches_facets(&fruit_1) {
        in_review_issues.push(&fruit_1);
    }
    if !ready_only && matches_facets(&fruit_2) {
        in_review_issues.push(&fruit_2);
    }

    let mut todo_issues: Vec<&LinearIssueSpec<'_>> = Vec::new();
    if matches_facets(&fruit_4) {
        todo_issues.push(&fruit_4);
    }

    let in_review_count = in_review_issues.len();
    let todo_count = todo_issues.len();
    let total_count = in_review_count + todo_count;

    let header_row_1 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .align(Align::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(label(
            "Linear",
            11.5,
            FontWeight::SemiBold,
            tokens.text_primary,
        ))
        .child(label(
            format!("{total_count}"),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(icon_btn(
            "linear-pane-refresh",
            "Refresh Linear issues",
            IconKind::Refresh,
            11.0,
            UiAction::ShowToast("Linear issues synced".into()),
            hovered_test_id,
            tokens,
        ))
        .child(icon_btn(
            "linear-pane-close",
            "Collapse Linear pane",
            IconKind::ChevronDown,
            12.0,
            UiAction::ToggleLinearPane,
            hovered_test_id,
            tokens,
        ));

    let ready_hovered = is_hovered(hovered_test_id, "linear-ready-filter");
    let (ready_bg, ready_border, ready_fg) = if ready_only {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if ready_hovered {
        (
            tokens.bg_surface_hover,
            tokens.border_medium,
            tokens.text_primary,
        )
    } else {
        (
            Color::TRANSPARENT,
            tokens.border_subtle,
            tokens.text_secondary,
        )
    };

    let mut ready_pill = Element::row(Role::Switch)
        .with_test_id("linear-ready-filter")
        .with_label("Ready")
        .with_selected(ready_only)
        .with_checked(Some(ready_only))
        .with_style(
            LayoutStyle::row()
                .h(20.0)
                .px(7.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, ready_border))
        .with_radius(999.0)
        .with_action(UiAction::ToggleLinearReadyFilter)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label("Ready", 10.0, FontWeight::Medium, ready_fg));
    if ready_bg.a > 0.0 {
        ready_pill = ready_pill.with_background(ready_bg);
    }

    let active_filter_count = usize::from(state.linear_assignee_filter != "assigned")
        + usize::from(state.linear_initiative_filter.is_some())
        + usize::from(state.linear_project_filter.is_some());
    let has_custom_filter = active_filter_count > 0;
    let filter_active = state.linear_filter_menu_open || has_custom_filter;
    let filter_hovered = is_hovered(hovered_test_id, "linear-filter-btn");
    let (filter_bg, filter_border, filter_fg) = if filter_active {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if filter_hovered {
        (
            tokens.bg_surface_hover,
            tokens.border_medium,
            tokens.text_primary,
        )
    } else {
        (
            Color::TRANSPARENT,
            tokens.border_subtle,
            tokens.text_secondary,
        )
    };

    let filter_btn_text = if has_custom_filter {
        format!("Filter ({active_filter_count})")
    } else {
        "Filter".to_string()
    };

    let mut filter_pill = Element::row(Role::Button)
        .with_test_id("linear-filter-btn")
        .with_label("Filter")
        .with_selected(filter_active)
        .with_style(
            LayoutStyle::row()
                .h(20.0)
                .px(7.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, filter_border))
        .with_radius(999.0)
        .with_action(UiAction::ToggleLinearFilterMenu)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Filter, filter_fg, 10.0))
        .child(label(filter_btn_text, 10.0, FontWeight::Medium, filter_fg));
    if filter_bg.a > 0.0 {
        filter_pill = filter_pill.with_background(filter_bg);
    }

    let header_row_2 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(ready_pill)
        .child(filter_pill)
        .child(spacer())
        .child(label(
            "just now",
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let in_review_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 9.5))
        .child(Element::icon(
            IconKind::TicketInReview,
            tokens.accent_text,
            13.0,
        ))
        .child(label(
            "In review",
            11.0,
            FontWeight::Medium,
            tokens.accent_text,
        ))
        .child(spacer())
        .child(label(
            format!("{in_review_count}"),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let mut group_in_review = Element::column(Role::List)
        .with_label("In review issues")
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .child(in_review_header);
    for issue in &in_review_issues {
        group_in_review =
            group_in_review.child(build_linear_issue_row(issue, hovered_test_id, tokens));
    }

    let todo_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 9.5))
        .child(Element::icon(
            IconKind::TicketTodo,
            tokens.text_muted,
            13.0,
        ))
        .child(label(
            "Todo",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(label(
            format!("{todo_count}"),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let mut group_todo = Element::column(Role::List)
        .with_label("Todo issues")
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .child(todo_header);
    for issue in &todo_issues {
        group_todo = group_todo.child(build_linear_issue_row(issue, hovered_test_id, tokens));
    }

    let suggest_hovered = is_hovered(hovered_test_id, "linear-suggest-wave");
    let mut suggest_btn = Element::row(Role::Button)
        .with_test_id("linear-suggest-wave")
        .with_label("Suggest wave")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.0,
            if suggest_hovered {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(6.0)
        .with_action(UiAction::ShowToast(format!(
            "Suggested wave ready ({total_count} issues)"
        )))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Sparkle, tokens.text_primary, 11.0))
        .child(label(
            "Suggest wave",
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));
    if suggest_hovered {
        suggest_btn = suggest_btn.with_background(tokens.bg_surface_hover);
    }

    let mut pane = Element::column(Role::Region)
        .with_test_id("linear-pane")
        .with_label("Linear issues")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(54.0, 16.0))
                .w(288.0)
                .padding(Edges::all(10.0))
                .gap(8.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(pop_shadow(tokens))
        .child(header_row_1)
        .child(header_row_2);

    if state.linear_initiative_filter.is_some() || state.linear_project_filter.is_some() {
        let mut active_badges = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(4.0)
                    .align(Align::Center)
                    .gap(4.0)
                    .shrink(0.0),
            );
        if let Some(init) = &state.linear_initiative_filter {
            active_badges = active_badges.child(
                Element::row(Role::Button)
                    .with_test_id("linear-active-initiative")
                    .with_label(format!("Initiative: {init}"))
                    .with_style(
                        LayoutStyle::row()
                            .h(18.0)
                            .px(6.0)
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(tokens.accent_soft)
                    .with_border(Border::new(1.0, tokens.accent_border))
                    .with_radius(999.0)
                    .with_action(UiAction::ToggleLinearInitiative(init.clone()))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .child(label(init.as_str(), 9.5, FontWeight::Medium, tokens.accent_text))
                    .child(Element::icon(IconKind::X, tokens.accent_text, 8.5)),
            );
        }
        if let Some(proj) = &state.linear_project_filter {
            active_badges = active_badges.child(
                Element::row(Role::Button)
                    .with_test_id("linear-active-project")
                    .with_label(format!("Project: {proj}"))
                    .with_style(
                        LayoutStyle::row()
                            .h(18.0)
                            .px(6.0)
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(tokens.accent_soft)
                    .with_border(Border::new(1.0, tokens.accent_border))
                    .with_radius(999.0)
                    .with_action(UiAction::ToggleLinearProject(proj.clone()))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .child(label(proj.as_str(), 9.5, FontWeight::Medium, tokens.accent_text))
                    .child(Element::icon(IconKind::X, tokens.accent_text, 8.5)),
            );
        }
        pane = pane.child(active_badges);
    }

    pane.child(group_in_review)
        .child(group_todo)
        .child(divider(tokens))
        .child(suggest_btn)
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

pub fn build_repo_popover(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let auto_selected = state.selected_project.is_none();
    let no_repo_selected = state.selected_project.as_deref() == Some(NO_REPO_PROJECT_ID);
    let pfs_selected = state.selected_project.as_deref() == Some("Pixel Fruit Shop");

    let auto_hovered = is_hovered(hovered_test_id, "repo-opt-auto");
    let mut item_auto = Element::row(Role::Button)
        .with_test_id("repo-opt-auto")
        .with_label("Auto project")
        .with_selected(auto_selected)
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
        .with_action(UiAction::SelectProject(None))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot(tokens.text_muted, 6.0))
        .child(label(
            "Auto project",
            11.5,
            FontWeight::Medium,
            tokens.text_strong,
        ));
    if auto_selected || auto_hovered {
        item_auto = item_auto.with_background(tokens.bg_selected);
    }

    let no_repo_hovered = is_hovered(hovered_test_id, "repo-opt-no-repo");
    let mut item_no_repo = Element::row(Role::Button)
        .with_test_id("repo-opt-no-repo")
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
        .with_action(UiAction::SelectProject(Some(
            NO_REPO_PROJECT_ID.to_string(),
        )))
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
        item_no_repo = item_no_repo.with_background(tokens.bg_selected);
    }

    let pfs_hovered = is_hovered(hovered_test_id, "repo-opt-pfs");
    let pfs_badge = Element::row(Role::Badge)
        .with_label("PFS")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_radius(5.0)
        .child(Element::text(
            "PFS",
            TextStyle {
                font: FontKind::Mono,
                size: 10.0,
                weight: FontWeight::Regular,
                line_height: 1.25,
                color: tokens.text_muted,
                align: TextAlign::Center,
                wrap: false,
            },
        ));

    let coral = Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff);
    let mut item_pfs = Element::row(Role::Button)
        .with_test_id("repo-opt-pfs")
        .with_label("Pixel Fruit Shop")
        .with_selected(pfs_selected)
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
        .with_action(UiAction::SelectProject(Some(
            "Pixel Fruit Shop".to_string(),
        )))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot(coral, 6.0))
        .child(label(
            "Pixel Fruit Shop",
            11.5,
            if pfs_selected {
                FontWeight::Medium
            } else {
                FontWeight::Regular
            },
            if pfs_selected {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ))
        .child(spacer())
        .child(pfs_badge);
    if pfs_selected || pfs_hovered {
        item_pfs = item_pfs.with_background(tokens.bg_selected);
    }

    let add_hovered = is_hovered(hovered_test_id, "repo-opt-add");
    let mut item_add = Element::row(Role::Button)
        .with_test_id("repo-opt-add")
        .with_label("Add project...")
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
        .with_action(UiAction::ShowToast(
            "Add repositories from Settings → General".into(),
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Plus, tokens.text_muted, 11.0))
        .child(label(
            "Add project...",
            11.5,
            FontWeight::Regular,
            if add_hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ));
    if add_hovered {
        item_add = item_add.with_background(tokens.bg_selected);
    }

    let sep = Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .w_full()
                .margin(Edges::xy(0.0, 3.0))
                .shrink(0.0),
        )
        .child(divider(tokens));

    let mut popover = Element::column(Role::Dialog)
        .with_test_id("repo-popover")
        .with_label("Select project")
        .with_style(
            LayoutStyle::column()
                .w(224.0)
                .padding(Edges::all(5.0))
                .gap(2.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(8.0)
        .with_shadow(pop_shadow(tokens))
        .child(item_auto)
        .child(item_no_repo);

    if !state.projects.is_empty() {
        let palette: [Color; 5] = [
            Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
            Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
            Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
            Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
            Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
        ];
        for (idx, proj) in state.projects.iter().enumerate() {
            let tid = format!("repo-opt-{}", proj.id);
            let selected = state.selected_project.as_deref() == Some(proj.name.as_str())
                || state.selected_project.as_deref() == Some(proj.id.as_str());
            let hovered = is_hovered(hovered_test_id, &tid);
            let dot_color = parse_hex_color(&proj.color).unwrap_or(palette[idx % palette.len()]);
            let mut row = Element::row(Role::Button)
                .with_test_id(tid)
                .with_label(proj.name.clone())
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
                .with_action(UiAction::SelectProject(Some(proj.name.clone())))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .child(dot(dot_color, 6.0))
                .child(label(
                    &proj.name,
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
                ))
                .child(spacer());
            if !proj.ticket_prefix.is_empty() {
                row = row.child(
                    Element::row(Role::Badge)
                        .with_label(proj.ticket_prefix.clone())
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(5.0, 1.0))
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .shrink(0.0),
                        )
                        .with_background(tokens.bg_surface)
                        .with_radius(5.0)
                        .child(Element::text(
                            &proj.ticket_prefix,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 10.0,
                                weight: FontWeight::Regular,
                                line_height: 1.25,
                                color: tokens.text_muted,
                                align: TextAlign::Center,
                                wrap: false,
                            },
                        )),
                );
            }
            if selected || hovered {
                row = row.with_background(tokens.bg_selected);
            }
            popover = popover.child(row);
        }
    } else if state.connection.is_demo() {
        popover = popover.child(item_pfs);
    } else {
        popover = popover.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(9.0).py(6.0))
                .child(label(
                    "No projects configured",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }

    popover = popover.child(sep).child(item_add);

    let aligner = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .max_w(680.0)
                .justify(Justify::End)
                .padding(Edges::new(0.0, 42.0, 0.0, 0.0)),
        )
        .child(popover);

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bottom_bar(70.0))
                .px(20.0)
                .align(Align::Center),
        )
        .child(aligner)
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
        .unwrap_or("Claude Haiku 5.5 (Medium)");
    let task_id = active_card
        .map(|c| c.task_id.clone())
        .unwrap_or_default();
    let card_auto = state
        .card_autonomy_overrides
        .get(&task_id)
        .copied()
        .unwrap_or(false);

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

    let active_decision_id = active_card.and_then(|c| c.decision_id.as_deref());
    let combined_messages: Vec<(String, String)> = if state.connection.is_demo() {
        state.discuss_messages.clone()
    } else {
        let mut msgs: Vec<(String, String)> = active_decision_id
            .and_then(|did| state.decision_chats.get(did))
            .map(|list| {
                list.iter()
                    .map(|m| (m.role.clone(), m.content.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (role, text) in &state.discuss_messages {
            if !msgs.iter().any(|(r, t)| r == role && t == text) {
                msgs.push((role.clone(), text.clone()));
            }
        }
        msgs
    };

    let thread_id = format!(
        "chat:{}",
        active_decision_id.unwrap_or(active_chat_id.as_str())
    );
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

#[allow(clippy::too_many_arguments)]
fn perf_metric_row(
    name: &str,
    detail: Option<&str>,
    value_text: &str,
    cap_text: &str,
    pct: Option<f32>,
    cap_ratio: f32,
    caps_enabled: bool,
    sub_label: &str,
    tokens: &ResolvedTokens,
) -> Element {
    let mut left = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
        .child(label(name, 11.0, FontWeight::Medium, tokens.text_primary));
    if let Some(extra) = detail {
        left = left.child(label(extra, 10.0, FontWeight::Regular, tokens.text_muted));
    }

    let value_color = if pct.is_some() {
        tokens.text_strong
    } else {
        tokens.text_muted
    };
    let right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(label(value_text, 11.0, FontWeight::SemiBold, value_color))
        .child(label(
            format!(" / {cap_text}"),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let top_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(left)
        .child(spacer())
        .child(right);

    let mut track = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().h(4.0).shrink(0.0).clip())
        .with_background(tokens.bg_surface_active)
        .with_radius(2.0);

    if let Some(ratio) = pct.map(|p| p.clamp(0.0, 1.0)) {
        if ratio > 0.0 {
            track = track.child(
                Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .width(Dim::Percent(ratio * 100.0))
                            .h_full(),
                    )
                    .with_background(tokens.success)
                    .with_radius(2.0),
            );
        }
    }

    let cap_tick_x = (240.0 * cap_ratio.clamp(0.0, 1.0) - 0.75).max(0.0);
    let cap_tick_color = if caps_enabled {
        tokens.text_secondary
    } else {
        tokens.text_secondary.with_alpha(0.4)
    };
    let cap_tick = Element::container(Role::Region)
        .with_style(LayoutStyle::default().absolute(Rect::new(cap_tick_x, 0.0, 1.5, 6.0)))
        .with_background(cap_tick_color)
        .with_radius(0.75);

    let bar_wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(track)
        .child(cap_tick);

    Element::column(Role::Region)
        .with_label(format!("{name} {value_text} / {cap_text}"))
        .with_style(LayoutStyle::column().w_full().gap(3.0).shrink(0.0))
        .child(top_row)
        .child(bar_wrap)
        .child(label(
            sub_label,
            9.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
}

fn perf_style_segment(
    test_id: &str,
    text: &str,
    selected: bool,
    style: PerfDisplayStyle,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let mut btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_selected(selected)
        .with_style(
            LayoutStyle::row()
                .h(19.0)
                .px(7.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(4.0)
        .with_action(UiAction::SetPerfDisplayStyle(style))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            text,
            10.0,
            if selected {
                FontWeight::Medium
            } else {
                FontWeight::Regular
            },
            if selected {
                tokens.text_strong
            } else if hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if selected {
        btn = btn.with_background(tokens.bg_surface_active);
    } else if hovered {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    btn
}

fn perf_switch_row(
    test_id: &str,
    title: &str,
    checked: bool,
    setting_key: &str,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let mut row = Element::row(Role::Switch)
        .with_test_id(test_id)
        .with_label(title)
        .with_checked(Some(checked))
        .with_selected(checked)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(22.0)
                .px(2.0)
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .with_radius(5.0)
        .with_action(UiAction::ToggleSettingBool(setting_key.to_string()))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            title,
            11.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ))
        .child(spacer())
        .child(switch_sm(checked, tokens));
    if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

pub fn build_perf_popover(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let (
        used,
        total,
        cpu,
        ram,
        gpu_opt,
        ram_detail,
        max_cpu,
        max_gpu,
        max_ram,
        caps_enabled,
        throttled_reason,
    ) = if let Some(c) = &state.compute {
        let ram_text = if c.ram_total_gb > 0.0 {
            Some(format!("{:.1}/{:.0} GB", c.ram_used_gb, c.ram_total_gb))
        } else {
            None
        };
        let throttle = if c.throttled {
            Some(
                c.throttle_reason
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Throttled by compute caps".to_string()),
            )
        } else {
            None
        };
        (
            c.active_tasks as u32,
            c.max_concurrent_tasks,
            c.cpu_pct.round().clamp(0.0, 100.0) as u8,
            c.ram_pct.round().clamp(0.0, 100.0) as u8,
            c.gpu_pct.map(|g| g.round().clamp(0.0, 100.0) as u8),
            ram_text,
            if c.max_cpu_pct > 0 { c.max_cpu_pct } else { 90 },
            if c.max_gpu_pct > 0 { c.max_gpu_pct } else { 85 },
            if c.max_ram_pct > 0 { c.max_ram_pct } else { 85 },
            c.caps_enabled,
            throttle,
        )
    } else {
        (
            u32::from(state.perf_slots_used),
            u32::from(state.perf_slots_total),
            state.perf_cpu_pct,
            state.perf_ram_pct,
            state.perf_gpu_pct,
            if state.connection.is_demo() {
                Some("33/48 GB".to_string())
            } else {
                None
            },
            90,
            85,
            85,
            state.compute_caps_enabled,
            None,
        )
    };
    let (gpu_detail, gpu_val, gpu_ratio) = match gpu_opt {
        Some(gpu) => (None, format!("{gpu}%"), Some(f32::from(gpu) / 100.0)),
        None => (Some("Unavailable"), "—".to_string(), None),
    };

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::Cpu, tokens.text_primary, 12.0))
        .child(label(
            "Performance",
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(spacer())
        .child(label(
            format!("{used}/{total} active"),
            10.5,
            FontWeight::Medium,
            tokens.text_muted,
        ));

    let mut metrics_section = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::all(12.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .child(header);

    if let Some(reason) = throttled_reason {
        metrics_section = metrics_section.child(
            Element::row(Role::Region)
                .with_test_id("perf-throttle-banner")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 5.0))
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.warning.with_alpha(0.14))
                .with_border(Border::new(1.0, tokens.warning.with_alpha(0.45)))
                .with_radius(6.0)
                .child(dot(tokens.warning, 5.5))
                .child(label(reason, 10.5, FontWeight::Medium, tokens.warning)),
        );
    }

    let cpu_cap_str = format!("{max_cpu}%");
    let cpu_cap_sub = format!("Cap {max_cpu}% · Resume < {}%", max_cpu.saturating_sub(10));
    let gpu_cap_str = format!("{max_gpu}%");
    let gpu_cap_sub = format!("Cap {max_gpu}% · Resume < {}%", max_gpu.saturating_sub(10));
    let ram_cap_str = format!("{max_ram}%");
    let ram_cap_sub = format!("Cap {max_ram}% · Resume < {}%", max_ram.saturating_sub(10));

    if state.perf_show_cpu {
        metrics_section = metrics_section.child(perf_metric_row(
            "CPU",
            None,
            &format!("{cpu}%"),
            &cpu_cap_str,
            Some(f32::from(cpu) / 100.0),
            f32::from(max_cpu) / 100.0,
            caps_enabled,
            &cpu_cap_sub,
            tokens,
        ));
    }
    if state.perf_show_gpu {
        metrics_section = metrics_section.child(perf_metric_row(
            "GPU",
            gpu_detail,
            &gpu_val,
            &gpu_cap_str,
            gpu_ratio,
            f32::from(max_gpu) / 100.0,
            caps_enabled,
            &gpu_cap_sub,
            tokens,
        ));
    }
    if state.perf_show_ram {
        metrics_section = metrics_section.child(perf_metric_row(
            "RAM",
            ram_detail.as_deref(),
            &format!("{ram}%"),
            &ram_cap_str,
            Some(f32::from(ram) / 100.0),
            f32::from(max_ram) / 100.0,
            caps_enabled,
            &ram_cap_sub,
            tokens,
        ));
    }
    if !state.perf_show_cpu && !state.perf_show_gpu && !state.perf_show_ram {
        metrics_section = metrics_section.child(label(
            "All metric gauges hidden",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }

    let is_three_chip = state.perf_display_style == PerfDisplayStyle::ThreeChip;
    let style_segment = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::all(2.0))
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(perf_style_segment(
            "perf-style-3chip",
            "3-Chip",
            is_three_chip,
            PerfDisplayStyle::ThreeChip,
            hovered_test_id,
            tokens,
        ))
        .child(perf_style_segment(
            "perf-style-compact",
            "Compact",
            !is_three_chip,
            PerfDisplayStyle::Compact,
            hovered_test_id,
            tokens,
        ));

    let style_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(2.0)
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            "Display style",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(style_segment);

    let controls_section = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(5.0)
                .shrink(0.0),
        )
        .child(style_row)
        .child(perf_switch_row(
            "perf-toggle-pause",
            "Pause compute queue",
            state.perf_pause_queue,
            "perf_pause_queue",
            hovered_test_id,
            tokens,
        ))
        .child(perf_switch_row(
            "perf-toggle-autopause",
            "Auto-pause running threads",
            state.perf_auto_pause,
            "perf_auto_pause",
            hovered_test_id,
            tokens,
        ))
        .child(perf_switch_row(
            "perf-toggle-autopilot",
            "Auto-pilot",
            state.perf_auto_pilot,
            "perf_auto_pilot",
            hovered_test_id,
            tokens,
        ));

    let settings_hovered = is_hovered(hovered_test_id, "perf-open-settings");
    let settings_fg = if settings_hovered {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let mut settings_btn = Element::row(Role::Button)
        .with_test_id("perf-open-settings")
        .with_label("Settings")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 2.0))
                .align(Align::Center)
                .gap(4.0)
                .shrink(0.0),
        )
        .with_radius(5.0)
        .with_action(UiAction::OpenSettings(SettingsSection::Providers))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Settings, settings_fg, 10.5))
        .child(label("Settings", 10.5, FontWeight::Medium, settings_fg));
    if settings_hovered {
        settings_btn = settings_btn.with_background(tokens.bg_surface_hover);
    }

    let caps_footer_text = if let Some(c) = &state.compute {
        if c.queued_tasks > 0 {
            format!(
                "{} · {} queued",
                if caps_enabled { "Caps active" } else { "Caps paused" },
                c.queued_tasks
            )
        } else if caps_enabled {
            "Caps active".to_string()
        } else {
            "Caps paused".to_string()
        }
    } else if caps_enabled {
        "Caps active".to_string()
    } else {
        "Caps paused".to_string()
    };

    let footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(12.0, 8.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            caps_footer_text,
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(settings_btn);

    let popover_top = if state.perf_display_style == PerfDisplayStyle::Compact {
        146.0
    } else {
        174.0
    };

    Element::column(Role::Dialog)
        .with_test_id("perf-popover")
        .with_label("Performance")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tr(popover_top, 16.0))
                .w(264.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(pop_shadow(tokens))
        .child(metrics_section)
        .child(divider(tokens))
        .child(controls_section)
        .child(divider(tokens))
        .child(footer)
}

fn linear_filter_section_heading(title: &str, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(4.0, 8.0, 1.0, 8.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(title, 9.5, FontWeight::SemiBold, tokens.text_muted))
}

fn linear_filter_assignee_row(
    test_id: &str,
    title: &str,
    value: &str,
    selected: bool,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let mut check_slot = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w(12.0)
            .h(12.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .shrink(0.0),
    );
    if selected {
        check_slot = check_slot.child(Element::icon(IconKind::Check, tokens.accent_text, 11.0));
    }

    let mut row = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(title)
        .with_selected(selected)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .px(8.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::SetLinearAssigneeFilter(value.to_string()))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(check_slot)
        .child(label(
            title,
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
    if selected {
        row = row.with_background(tokens.bg_selected);
    } else if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

#[allow(clippy::too_many_arguments)]
fn linear_filter_facet_row(
    test_id: &str,
    title: &str,
    count: &str,
    selected: bool,
    action: UiAction,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = is_hovered(hovered_test_id, test_id);
    let mut check_slot = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w(12.0)
            .h(12.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .shrink(0.0),
    );
    if selected {
        check_slot = check_slot.child(Element::icon(IconKind::Check, tokens.accent_text, 11.0));
    }

    let mut row = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(title)
        .with_selected(selected)
        .with_checked(Some(selected))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .px(8.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(check_slot)
        .child(label(
            title,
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
        ))
        .child(spacer())
        .child(label(
            count,
            10.5,
            FontWeight::Regular,
            if selected {
                tokens.accent_text
            } else {
                tokens.text_muted
            },
        ));
    if selected {
        row = row.with_background(tokens.bg_selected);
    } else if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}

pub fn build_linear_filter_menu(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let clear_hovered = is_hovered(hovered_test_id, "linear-filter-clear");
    let has_custom_filter = state.linear_assignee_filter != "assigned"
        || state.linear_initiative_filter.is_some()
        || state.linear_project_filter.is_some();
    let clear_action = if state.linear_assignee_filter != "assigned" {
        UiAction::SetLinearAssigneeFilter("assigned".to_string())
    } else if let Some(init) = &state.linear_initiative_filter {
        UiAction::ToggleLinearInitiative(init.clone())
    } else if let Some(proj) = &state.linear_project_filter {
        UiAction::ToggleLinearProject(proj.clone())
    } else {
        UiAction::SetLinearAssigneeFilter("assigned".to_string())
    };
    let mut clear_row = Element::row(Role::Button)
        .with_test_id("linear-filter-clear")
        .with_label("Clear filters")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .px(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(clear_action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            "Clear filters",
            11.5,
            FontWeight::Medium,
            if clear_hovered || has_custom_filter {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if clear_hovered {
        clear_row = clear_row.with_background(tokens.bg_surface_hover);
    }

    let is_assigned = state.linear_assignee_filter == "assigned";
    let is_all = state.linear_assignee_filter == "all";

    let mut menu = Element::column(Role::Dialog)
        .with_test_id("linear-filter-menu")
        .with_label("Filter Linear issues")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(88.0, 308.0))
                .w(224.0)
                .padding(Edges::all(8.0))
                .gap(4.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(10.0)
        .with_shadow(pop_shadow(tokens))
        .child(clear_row)
        .child(divider(tokens))
        .child(linear_filter_section_heading("ASSIGNEE", tokens))
        .child(linear_filter_assignee_row(
            "linear-filter-assigned",
            "Assigned to me",
            "assigned",
            is_assigned,
            hovered_test_id,
            tokens,
        ))
        .child(linear_filter_assignee_row(
            "linear-filter-all",
            "All issues",
            "all",
            is_all,
            hovered_test_id,
            tokens,
        ));

    if state.connection.is_demo() {
        let initiative_selected =
            state.linear_initiative_filter.as_deref() == Some("Sell more fruit");
        let project_selected = state.linear_project_filter.as_deref() == Some("Winter shop");
        menu = menu
            .child(linear_filter_section_heading("INITIATIVE", tokens))
            .child(linear_filter_facet_row(
                "linear-filter-initiative-0",
                "Sell more fruit",
                "3",
                initiative_selected,
                UiAction::ToggleLinearInitiative("Sell more fruit".to_string()),
                hovered_test_id,
                tokens,
            ))
            .child(linear_filter_section_heading("PROJECT", tokens))
            .child(linear_filter_facet_row(
                "linear-filter-project-0",
                "Winter shop",
                "3",
                project_selected,
                UiAction::ToggleLinearProject("Winter shop".to_string()),
                hovered_test_id,
                tokens,
            ));
    } else {
        let mut init_counts: Vec<(String, usize)> = Vec::new();
        let mut proj_counts: Vec<(String, usize)> = Vec::new();
        for issue in &state.linear_issues {
            if let Some(proj) = issue.project.as_ref().filter(|p| !p.name.is_empty()) {
                if let Some(entry) = proj_counts.iter_mut().find(|(n, _)| n == &proj.name) {
                    entry.1 += 1;
                } else {
                    proj_counts.push((proj.name.clone(), 1));
                }
                for init in &proj.initiatives {
                    if init.name.is_empty() {
                        continue;
                    }
                    if let Some(entry) = init_counts.iter_mut().find(|(n, _)| n == &init.name) {
                        entry.1 += 1;
                    } else {
                        init_counts.push((init.name.clone(), 1));
                    }
                }
            }
        }
        if !init_counts.is_empty() {
            menu = menu.child(linear_filter_section_heading("INITIATIVE", tokens));
            for (idx, (name, count)) in init_counts.into_iter().take(5).enumerate() {
                let selected = state.linear_initiative_filter.as_deref() == Some(name.as_str());
                let tid = format!("linear-filter-initiative-{idx}");
                let count_str = count.to_string();
                menu = menu.child(linear_filter_facet_row(
                    &tid,
                    &name,
                    &count_str,
                    selected,
                    UiAction::ToggleLinearInitiative(name.clone()),
                    hovered_test_id,
                    tokens,
                ));
            }
        }
        if !proj_counts.is_empty() {
            menu = menu.child(linear_filter_section_heading("PROJECT", tokens));
            for (idx, (name, count)) in proj_counts.into_iter().take(5).enumerate() {
                let selected = state.linear_project_filter.as_deref() == Some(name.as_str());
                let tid = format!("linear-filter-project-{idx}");
                let count_str = count.to_string();
                menu = menu.child(linear_filter_facet_row(
                    &tid,
                    &name,
                    &count_str,
                    selected,
                    UiAction::ToggleLinearProject(name.clone()),
                    hovered_test_id,
                    tokens,
                ));
            }
        }
    }

    menu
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
