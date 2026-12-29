use super::{surface_id, Composer};
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, CanvasMode, CanvasStyle, Color, ComposerAction, CursorKind, Ease, Edges,
    FontKind, FontWeight, IconKind, LayerKind, LinearAction, ResolvedTokens, Role, SettingsSection,
    Shadow, TextAlign, TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{badge, divider, label, paragraph, scroll_area, spacer, Tone};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::{LinearCommand, LinearErrorCode, LinearIssue};
use roger_state::features::composer::LAUNCHER_DRAFT;
use roger_state::logic::integrations::linear_mentions::truncate_preview_text;
use roger_state::logic::integrations::slash_skills::filter_slash_skills;

const PLACEMENT: Placement = Placement {
    side: Side::Top,
    align: Align::Center,
    offset: 8.0,
};

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn menu_width(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> f32 {
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    if props.draft == LAUNCHER_DRAFT {
        let quiet_light = ctx.state.canvas_mode == CanvasMode::Orbit25
            && ctx.state.canvas_style == CanvasStyle::Orbit25Light;
        let max_w = if quiet_light { 500.0 } else { 680.0 };
        (stage_w - 40.0).clamp(320.0, max_w)
    } else {
        (stage_w - 40.0).clamp(280.0, 520.0)
    }
}

fn skill_blue(tokens: &ResolvedTokens) -> Color {
    match tokens.theme {
        ThemeMode::Dark => Color::from_rgba8(0x60, 0xa5, 0xfa, 0xff),
        ThemeMode::Light => Color::from_rgba8(0x1d, 0x4e, 0xd8, 0xff),
    }
}

fn popover_shell(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    id: &str,
    aria_label: &str,
    content: Element,
) -> Element {
    let tokens = ctx.tokens;
    let key = format!("popover:{id}");
    let shown = ctx.ui.motion.value(&key, 0.0);
    content
        .with_test_id(id)
        .with_label(aria_label)
        .with_background(tokens.bg_elevated)
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
        .with_layer(LayerSpec {
            kind: LayerKind::Popover,
            anchor: Some(Anchor::Node(surface_id(props))),
            placement: PLACEMENT,
            dismiss: Some(UiAction::Ui(UiCommand::DismissTrigger {
                id: props.field.into(),
            })),
            takes_focus: false,
            autofocus: None,
            inert: false,
        })
        .with_motion(key, 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (shown - 1.0) * 2.0)
}

fn state_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    icon: Option<IconKind>,
    primary: bool,
    disabled: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id) && !disabled;
    let (bg, border, fg) = if primary {
        (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        )
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text)
        .with_action(action)
        .with_disabled(disabled)
        .with_focusable(!disabled)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    if disabled {
        btn = btn.with_effects(0.45, 0.0, 0.0);
    }
    if let Some(icon) = icon {
        btn = btn.child(Element::icon(icon, fg, 12.0));
    }
    btn.child(label(text, 11.0, FontWeight::Medium, fg))
}

pub fn menus(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Vec<Element> {
    if !ctx.ui.is_focused(props.field) {
        return Vec::new();
    }
    let Some(editor) = ctx.ui.editors.get(props.field) else {
        return Vec::new();
    };
    if let Some(trigger) = editor.trigger('/') {
        return vec![skills_menu(ctx, props, trigger.range, trigger.query)];
    }
    if let Some(trigger) = editor.trigger('@') {
        return vec![linear_menu(ctx, props, trigger.range, trigger.query)];
    }
    Vec::new()
}

fn skills_menu(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    range: (usize, usize),
    query: &str,
) -> Element {
    let tokens = ctx.tokens;
    let field = props.field;
    let width = menu_width(ctx, props);
    let skills = &ctx.state.features.chats.skills;
    let loading = skills.is_empty()
        && ctx.state.chat.as_ref().is_some_and(|chat| {
            ctx.state.is_loading(roger_protocol::ChatCommand::Skills {
                chat_id: Some(chat.id.clone()),
                project_id: ctx.state.launcher_project_id(),
                agent_id: Some(chat.agent_id.clone()).filter(|id| !id.is_empty()),
            })
        });
    let found = filter_slash_skills(skills, query);
    let count = if loading {
        "Loading…".to_string()
    } else {
        counted(found.len(), "skill")
    };

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(4.0, 8.0, 6.0, 8.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
                .child(Element::icon(IconKind::Sparkle, tokens.text_secondary, 12.0))
                .child(label("Skills", 11.5, FontWeight::Medium, tokens.text_secondary)),
        )
        .child(label(count, 11.0, FontWeight::Regular, tokens.text_muted));

    let body = if found.is_empty() {
        let empty = if loading {
            "Loading skills…".to_string()
        } else if query.is_empty() {
            "No skills loaded".to_string()
        } else {
            format!("No matching skills for \"/{query}\"")
        };
        Element::row(Role::Region)
            .with_test_id(format!("{field}-menu-empty"))
            .with_label(empty.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 12.0))
                    .justify(Justify::Center)
                    .align(Align::Center),
            )
            .child(label(empty, 12.5, FontWeight::Regular, tokens.text_muted))
    } else {
        let highlighted = ctx.ui.popovers.highlighted();
        let has_highlighted = highlighted.is_some_and(|h| {
            found
                .iter()
                .any(|s| h == format!("{field}-skill-{}", s.name))
        });
        let rows: Vec<Element> = found
            .into_iter()
            .enumerate()
            .map(|(idx, skill)| {
                let id = format!("{field}-skill-{}", skill.name);
                let active = ctx.is_hovered(&id)
                    || highlighted == Some(id.as_str())
                    || (!has_highlighted && idx == 0);
                let insert = UiCommand::InsertText {
                    id: field.to_string(),
                    text: format!("/{} ", skill.name),
                    range: Some(range),
                };
                let mut top = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(7.0)
                            .align(Align::Center)
                            .min_w(0.0),
                    )
                    .child(label(
                        format!("/{}", skill.name),
                        13.0,
                        FontWeight::SemiBold,
                        skill_blue(tokens),
                    ));
                if let Some(argument) = skill.argument_hint.as_deref() {
                    top = top.child(
                        label(argument, 11.5, FontWeight::Regular, tokens.text_muted)
                            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                            .ellipsis(),
                    );
                } else {
                    top = top.child(spacer());
                }
                if skill.source == "project" || skill.source == "builtin" {
                    let text = if skill.source == "builtin" {
                        "roger"
                    } else {
                        "project"
                    };
                    top = top.child(badge(text, Tone::Accent, tokens));
                }
                let mut row = Element::column(Role::MenuItem)
                    .with_test_id(id)
                    .with_label(format!("/{}", skill.name))
                    .with_action(UiAction::Ui(insert))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_radius(9.0)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .min_w(0.0)
                            .padding(Edges::xy(10.0, 7.0))
                            .gap(2.0)
                            .shrink(0.0)
                            .clip(),
                    )
                    .child(top);
                if !skill.description.is_empty() {
                    row = row.child(
                        label(
                            &skill.description,
                            12.0,
                            FontWeight::Regular,
                            tokens.text_secondary,
                        )
                        .ellipsis(),
                    );
                }
                if active {
                    row = row.with_background(tokens.bg_surface_hover);
                }
                row
            })
            .collect();
        let mut scroller = scroll_area(ctx.ui, &format!("{field}-skills-list"), tokens)
            .with_role(Role::Menu)
            .arrow_navigation(false)
            .children(rows);
        scroller.style = scroller
            .style
            .w_full()
            .max_h(280.0)
            .padding(Edges::new(4.0, 2.0, 2.0, 2.0))
            .gap(2.0)
            .clip();
        scroller
    };

    let content = Element::column(Role::Menu)
        .with_style(LayoutStyle::column().w(width).p(6.0).clip())
        .arrow_navigation(false)
        .child(header)
        .child(divider(tokens))
        .child(body);

    popover_shell(
        ctx,
        props,
        &format!("{field}-skills-menu"),
        "Loaded skills",
        content,
    )
}

struct Found<'a> {
    id: &'a str,
    code: &'a str,
    title: &'a str,
    status: &'a str,
}

fn found_issues<'a>(ctx: &RenderCtx<'a>, query: &str) -> Vec<Found<'a>> {
    let query = query.to_lowercase();
    let matches = |code: &str, title: &str| {
        code.to_lowercase().contains(&query) || title.to_lowercase().contains(&query)
    };
    let assigned = ctx.state.linear_issues.iter().map(|issue| Found {
        id: &issue.id,
        code: &issue.identifier,
        title: &issue.title,
        status: &issue.state.name,
    });
    let searched: &[LinearIssue] = if query.is_empty() {
        &[]
    } else {
        &ctx.state.features.linear.search_results
    };
    let mut found: Vec<Found<'a>> = assigned
        .filter(|issue| matches(issue.code, issue.title))
        .collect();
    for issue in searched {
        if found.iter().all(|known| known.id != issue.id) {
            found.push(Found {
                id: &issue.id,
                code: &issue.identifier,
                title: &issue.title,
                status: &issue.status,
            });
        }
    }
    found
}

fn linear_menu(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    range: (usize, usize),
    query: &str,
) -> Element {
    let tokens = ctx.tokens;
    let field = props.field;
    let width = menu_width(ctx, props);
    let error = ctx.state.features.linear.error.as_ref();
    let unconfigured = ctx
        .state
        .features
        .settings
        .external
        .as_ref()
        .is_some_and(|ext| !ext.linear.configured);
    let needs_setup =
        error.is_some_and(|error| error.code == LinearErrorCode::NotConfigured) || unconfigured;
    let found = if needs_setup {
        Vec::new()
    } else {
        found_issues(ctx, query)
    };
    let loading = ctx.state.is_loading(LinearCommand::Assigned {
        assignee: ctx.state.linear_scope(),
    });
    let searching = !query.is_empty()
        && ctx.state.is_loading(LinearCommand::Search {
            q: Some(query.to_string()),
            status: None,
        });

    let count = if loading {
        Some("Loading…".to_string())
    } else if searching {
        Some("Searching…".to_string())
    } else if !needs_setup && error.is_none() {
        Some(counted(found.len(), "issue"))
    } else {
        None
    };

    let mut header_right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0));
    if let Some(count) = count {
        header_right = header_right.child(label(count, 11.0, FontWeight::Regular, tokens.text_muted));
    }
    if !needs_setup {
        let refresh_id = format!("{field}-menu-refresh");
        let disabled = loading || searching;
        let hovered = ctx.is_hovered(&refresh_id) && !disabled;
        let mut refresh_btn = Element::row(Role::Button)
            .with_test_id(refresh_id)
            .with_label("Refresh Linear issues")
            .with_tooltip("Refresh Linear issues")
            .with_action(LinearAction::Refresh.into())
            .with_disabled(disabled)
            .with_focusable(!disabled)
            .with_cursor(CursorKind::Pointer)
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .w(22.0)
                    .h(22.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                IconKind::Refresh,
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
                11.0,
            ));
        if hovered {
            refresh_btn = refresh_btn.with_background(tokens.bg_surface_hover);
        }
        header_right = header_right.child(refresh_btn);
    }

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(4.0, 8.0, 6.0, 8.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
                .child(Element::icon(IconKind::Ticket, tokens.text_secondary, 12.0))
                .child(label(
                    "Linear issues",
                    11.5,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        )
        .child(header_right);

    let open_settings = UiAction::OpenSettings(SettingsSection::Integrations);
    let body = if needs_setup {
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 14.0))
                    .gap(5.0)
                    .align(Align::Center),
            )
            .child(label(
                "Linear is not connected yet",
                12.5,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(
                Element::text(
                    "Add your Linear API key in Settings to mention and attach issues with @.",
                    TextStyle {
                        font: FontKind::Sans,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.text_secondary,
                        align: TextAlign::Center,
                        wrap: true,
                    },
                )
                .with_style(LayoutStyle::default().max_w(340.0)),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .margin(Edges::new(4.0, 0.0, 0.0, 0.0))
                            .gap(6.0)
                            .align(Align::Center),
                    )
                    .child(state_button(
                        ctx,
                        &format!("{field}-menu-connect"),
                        "Connect Linear",
                        Some(IconKind::Settings),
                        true,
                        false,
                        open_settings,
                    )),
            )
    } else if let Some(err) = error.filter(|_| found.is_empty()) {
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 14.0))
                    .gap(5.0)
                    .align(Align::Center),
            )
            .child(label(
                "Couldn't load Linear issues",
                12.5,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(
                Element::text(
                    err.message.clone(),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.text_secondary,
                        align: TextAlign::Center,
                        wrap: true,
                    },
                )
                .with_style(LayoutStyle::default().max_w(340.0)),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .margin(Edges::new(4.0, 0.0, 0.0, 0.0))
                            .gap(6.0)
                            .align(Align::Center),
                    )
                    .child(state_button(
                        ctx,
                        &format!("{field}-menu-retry"),
                        "Retry",
                        None,
                        true,
                        loading,
                        LinearAction::Refresh.into(),
                    ))
                    .child(state_button(
                        ctx,
                        &format!("{field}-menu-key"),
                        "Check API Key",
                        Some(IconKind::Settings),
                        false,
                        false,
                        open_settings,
                    )),
            )
    } else if found.is_empty() {
        let empty = if searching {
            format!("Searching Linear for \"@{query}\"…")
        } else if loading {
            "Loading Linear issues…".to_string()
        } else if query.is_empty() {
            "No Linear issues found".to_string()
        } else {
            format!("No matching Linear issues for \"@{query}\"")
        };
        let mut row = Element::row(Role::Region)
            .with_test_id(format!("{field}-menu-empty"))
            .with_label(empty.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 14.0))
                    .gap(6.0)
                    .justify(Justify::Center)
                    .align(Align::Center),
            );
        if searching || loading {
            row = row.child(Element::icon(IconKind::Loader2, tokens.text_muted, 12.0));
        }
        row.child(label(empty, 12.5, FontWeight::Regular, tokens.text_muted))
    } else {
        let stacked = width < 520.0;
        let highlighted = ctx.ui.popovers.highlighted();
        let active_idx = highlighted
            .and_then(|h| {
                found
                    .iter()
                    .position(|issue| h == format!("{field}-issue-{}", issue.code))
            })
            .unwrap_or(0);
        let rows: Vec<Element> = found
            .iter()
            .enumerate()
            .map(|(idx, issue)| {
                let id = format!("{field}-issue-{}", issue.code);
                let active = ctx.is_hovered(&id) || idx == active_idx;
                let mention = ComposerAction::Mention {
                    field: field.to_string(),
                    draft: props.draft.to_string(),
                    range,
                    issue_id: issue.id.to_string(),
                };
                let mut row = Element::row(Role::MenuItem)
                    .with_test_id(id)
                    .with_label(format!("{} {}", issue.code, issue.title))
                    .with_action(mention.into())
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_radius(8.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(8.0, 6.0))
                            .gap(7.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .shrink(0.0)
                            .clip(),
                    )
                    .child(Element::text(
                        issue.code,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.5,
                            weight: FontWeight::SemiBold,
                            line_height: 1.35,
                            color: tokens.accent_text,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    ))
                    .child(
                        label(issue.title, 12.5, FontWeight::Regular, tokens.text_primary)
                            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                            .ellipsis(),
                    );
                if !issue.status.is_empty() {
                    row = row.child(badge(issue.status, Tone::Muted, tokens));
                }
                if active {
                    row = row.with_background(tokens.bg_surface_hover);
                }
                row
            })
            .collect();

        let mut list = scroll_area(ctx.ui, &format!("{field}-linear-list"), tokens)
            .with_role(Role::Menu)
            .arrow_navigation(false)
            .children(rows);
        list.style = list
            .style
            .max_h(if stacked { 170.0 } else { 270.0 })
            .padding(Edges::new(4.0, 2.0, 2.0, 2.0))
            .gap(2.0)
            .min_w(0.0)
            .clip();
        if stacked {
            list.style = list.style.w_full();
        } else {
            list.style = list.style.grow(1.15);
        }

        let active_issue = &found[active_idx];
        let description = ctx
            .state
            .features
            .linear
            .search_results
            .iter()
            .find(|known| known.id == active_issue.id)
            .map(|known| truncate_preview_text(&known.description, 400).text)
            .filter(|text| !text.is_empty());

        let mut preview = Element::column(Role::Region)
            .with_test_id(format!("{field}-mention-preview"))
            .with_label(format!("Preview of {}", active_issue.code))
            .with_style(if stacked {
                LayoutStyle::column()
                    .w_full()
                    .max_h(150.0)
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(8.0)
                    .min_w(0.0)
                    .clip()
            } else {
                LayoutStyle::column()
                    .grow(0.95)
                    .max_h(270.0)
                    .padding(Edges::xy(11.0, 10.0))
                    .gap(8.0)
                    .min_w(0.0)
                    .clip()
            })
            .child(label(
                format!("{} · {}", active_issue.code, active_issue.status),
                tokens.size_xs,
                FontWeight::Medium,
                tokens.text_muted,
            ))
            .child(paragraph(active_issue.title, 12.5, tokens.text_primary, 1.35));
        if let Some(description) = description {
            preview = preview.child(paragraph(description, 11.5, tokens.text_secondary, 1.4));
        }
        preview = preview.child(spacer()).child(label(
            "Enter or click to mention & attach",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));

        if stacked {
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().min_w(0.0))
                .child(list)
                .child(divider(tokens))
                .child(preview)
        } else {
            let vdiv = Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                .with_background(tokens.border_subtle);
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().min_w(0.0))
                .child(list)
                .child(vdiv)
                .child(preview)
        }
    };

    let content = Element::column(Role::Menu)
        .with_style(LayoutStyle::column().w(width).p(6.0).clip())
        .arrow_navigation(false)
        .child(header)
        .child(divider(tokens))
        .child(body);

    popover_shell(
        ctx,
        props,
        &format!("{field}-linear-menu"),
        "Linear issues",
        content,
    )
}
