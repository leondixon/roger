use roger_state::logic::plan::card_deck::should_show_card_header_title;
use super::head::{
    artifacts_footer, request_action_button, request_header, request_mono_pill, RequestButtonTone,
};
use super::thread::follow_up_dock;
use crate::features::status_chips::relations_strip;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, IconKind, PermissionTier,
    RichText, Role, SettingsSection, TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::{diff_view, divider, hstack, paragraph, wrapping_row};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{PermissionOption, PermissionRequestEvent, StreamTarget, ToolCallRecord};
use roger_state::approvals::{classify_permission_option, option_for_tier, pick_rule_option};
use roger_state::logic::review::diff::is_unified_diff;
use roger_state::DeckCard;
use serde_json::Value;

const PREVIEW_MAX_LINES: usize = 6;
const PREVIEW_ID: &str = "perm-preview";

fn preview_text(input: &Value) -> String {
    match input {
        Value::Null => return String::new(),
        Value::String(text) => return text.clone(),
        Value::Object(fields) => {
            match fields.get("command").or_else(|| fields.get("cmd")) {
                Some(Value::String(command)) => return command.clone(),
                Some(Value::Array(parts)) => {
                    let parts: Vec<String> = parts
                        .iter()
                        .map(|part| {
                            part.as_str()
                                .map_or_else(|| part.to_string(), str::to_string)
                        })
                        .collect();
                    return parts.join(" ");
                }
                _ => {}
            }
            let path = ["file_path", "path", "abs_path", "filePath"]
                .iter()
                .find_map(|key| fields.get(*key));
            if let Some(Value::String(path)) = path {
                return path.clone();
            }
        }
        _ => {}
    }
    serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string())
}

fn tool_call<'a>(
    ctx: &'a RenderCtx<'_>,
    request: &PermissionRequestEvent,
) -> Option<&'a ToolCallRecord> {
    let target = StreamTarget::Orchestrator {
        chat_id: request.chat_id.clone(),
    };
    ctx.state
        .features
        .chats
        .live_reply(&target)?
        .tool_calls
        .iter()
        .find(|call| call.id == request.tool_call_id)
}

fn preview(ctx: &RenderCtx<'_>, request: &PermissionRequestEvent) -> Option<Element> {
    let tokens = ctx.tokens;
    let call = tool_call(ctx, request)?;
    let text = call.input.as_ref().map(preview_text).unwrap_or_default();
    let diff = call.diff.as_deref().filter(|diff| is_unified_diff(diff));
    if text.is_empty() && diff.is_none() {
        return None;
    }
    let mut block = Element::column(Role::Region)
        .with_test_id(PREVIEW_ID)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    if !text.is_empty() {
        let lines = text.lines().count();
        let expanded = ctx
            .state
            .features
            .cards
            .expanded_previews
            .contains(&request.id);
        let shown = if expanded || lines <= PREVIEW_MAX_LINES {
            text.clone()
        } else {
            text.lines()
                .take(PREVIEW_MAX_LINES)
                .collect::<Vec<_>>()
                .join("\n")
        };
        block = block.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(divider(tokens))
                .child(
                    Element::column(Role::Region)
                        .with_test_id("perm-preview-code")
                        .with_label("Requested action")
                        .with_value(shown.clone())
                        .with_style(
                            LayoutStyle::column()
                                .w_full()
                                .py(10.0)
                                .shrink(0.0)
                                .clip(),
                        )
                        .child(Element::text(
                            shown,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 11.5,
                                weight: FontWeight::Regular,
                                line_height: 1.5,
                                color: tokens.text_primary,
                                align: TextAlign::Left,
                                wrap: true,
                            },
                        )),
                )
                .child(divider(tokens)),
        );
        if lines > PREVIEW_MAX_LINES {
            let toggle_label = if expanded {
                "Show less".to_string()
            } else {
                format!("Show all {lines} lines")
            };
            let hovered = ctx.is_hovered("perm-preview-toggle");
            let focused = ctx.is_focused("perm-preview-toggle");
            let toggle_style = TextStyle {
                font: FontKind::Sans,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.accent_text,
                align: TextAlign::Left,
                wrap: false,
            };
            let mut span = TextSpan::new(toggle_label.clone(), &toggle_style);
            span.underline = hovered;
            let mut toggle = Element::row(Role::Button)
                .with_test_id("perm-preview-toggle")
                .with_label(toggle_label)
                .with_action(CardsAction::TogglePreview(request.id.clone()).into())
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .with_style(LayoutStyle::row().py(2.0).align(Align::Center).shrink(0.0))
                .child(Element::rich_text(RichText::new(&toggle_style, vec![span])));
            if focused {
                toggle = toggle
                    .with_border(Border::new(1.0, tokens.focus_ring))
                    .with_radius(4.0);
            }
            block = block.child(hstack(0.0).child(toggle));
        }
    }
    if let Some(diff) = diff {
        block = block.child(diff_view(diff, tokens));
    }
    Some(block)
}

struct Choice<'a> {
    id: String,
    label: &'a str,
    tone: RequestButtonTone,
    icon: (IconKind, f32),
    kbd: Option<&'a str>,
    pill_badge: Option<&'a str>,
    tooltip: Option<String>,
    tier: PermissionTier,
    option_id: Option<&'a str>,
}

fn choice_button(
    ctx: &RenderCtx<'_>,
    request: &PermissionRequestEvent,
    choice: Choice<'_>,
    busy: bool,
) -> Element {
    let action = CardsAction::AnswerPermission {
        permission_id: request.id.clone(),
        tier: choice.tier,
        option_id: choice.option_id.map(str::to_string),
    };
    let button = request_action_button(
        ctx,
        &choice.id,
        choice.label,
        choice.tone,
        Some(choice.icon),
        choice.kbd,
        choice.pill_badge,
        action.into(),
        busy,
    );
    match choice.tooltip {
        Some(tooltip) => button.with_tooltip(tooltip),
        None => button,
    }
}

fn provider_name(option: Option<&PermissionOption>, ours: &str) -> Option<String> {
    option
        .filter(|option| option.name != ours)
        .map(|option| format!("Provider option: {}", option.name))
}

fn choices(
    ctx: &RenderCtx<'_>,
    request: &PermissionRequestEvent,
    project: Option<&str>,
) -> Element {
    let options = &request.options;
    let tier = |tier| option_for_tier(options, tier);
    let once = tier(PermissionTier::Once);
    let deny = tier(PermissionTier::Deny);
    let remembers = ctx.state.can_remember_permission(request);
    let can_remember = remembers && pick_rule_option(options).is_some();
    let busy = ctx.state.is_answering_permission(&request.id);

    let mut main: Vec<Choice<'_>> = Vec::new();
    if let Some(option) = once {
        main.push(Choice {
            id: "perm-allow-once".into(),
            label: "Allow once",
            tone: RequestButtonTone::Primary,
            icon: (IconKind::Check, 13.0),
            kbd: Some("⏎"),
            pill_badge: None,
            tooltip: provider_name(once, "Allow once"),
            tier: PermissionTier::Once,
            option_id: Some(&option.option_id),
        });
    }
    if can_remember {
        let primary = once.is_none();
        main.push(Choice {
            id: "perm-allow-session".into(),
            label: "Allow for this session",
            tone: if primary {
                RequestButtonTone::Primary
            } else {
                RequestButtonTone::Secondary
            },
            icon: (IconKind::Clock, 12.0),
            kbd: primary.then_some("⏎"),
            pill_badge: None,
            tooltip: Some("Don’t ask again for this exact action until Roger restarts".into()),
            tier: PermissionTier::Session,
            option_id: None,
        });
        main.push(Choice {
            id: "perm-always".into(),
            label: "Always allow",
            tone: RequestButtonTone::Secondary,
            icon: (IconKind::Repeat, 12.0),
            kbd: None,
            pill_badge: Some(if project.is_some() {
                "⟳ always"
            } else {
                "⟳ session"
            }),
            tooltip: None,
            tier: PermissionTier::Always,
            option_id: None,
        });
    }

    // why: where nothing can be remembered, an allow the buttons above do not stand for is offered
    // under the provider's own name, so its reach is not Roger's promise. With "Allow once" there,
    // the lasting options stay hidden.
    let hidden = remembers || once.is_some();
    let absorbed: Vec<&str> = [
        once,
        tier(PermissionTier::Session).filter(|_| hidden),
        tier(PermissionTier::Always).filter(|_| hidden),
        deny,
    ]
    .into_iter()
    .flatten()
    .map(|option| option.option_id.as_str())
    .collect();
    // why: an extra option is answered with exactly its own id and never saves a rule.
    let extra: Vec<Choice<'_>> = options
        .iter()
        .filter(|option| !absorbed.contains(&option.option_id.as_str()))
        .map(|option| {
            let kind = classify_permission_option(option);
            Choice {
                id: format!("perm-option-{}", option.option_id),
                label: &option.name,
                tone: if kind == PermissionTier::Deny {
                    RequestButtonTone::QuietDanger
                } else {
                    RequestButtonTone::Secondary
                },
                icon: match kind {
                    PermissionTier::Deny => (IconKind::X, 13.0),
                    PermissionTier::Always => (IconKind::Repeat, 12.0),
                    PermissionTier::Once | PermissionTier::Session => (IconKind::Check, 13.0),
                },
                kbd: None,
                pill_badge: None,
                tooltip: Some("Provider option".into()),
                tier: if kind == PermissionTier::Deny {
                    PermissionTier::Deny
                } else {
                    PermissionTier::Once
                },
                option_id: Some(&option.option_id),
            }
        })
        .collect();

    main.push(Choice {
        id: "perm-deny".into(),
        label: if deny.is_some() { "Deny" } else { "Cancel" },
        tone: RequestButtonTone::QuietDanger,
        icon: (IconKind::X, 13.0),
        kbd: Some("⎋"),
        pill_badge: None,
        tooltip: provider_name(deny, "Deny"),
        tier: PermissionTier::Deny,
        option_id: deny.map(|option| option.option_id.as_str()),
    });

    let row = |choices: Vec<Choice<'_>>| {
        let mut el = wrapping_row(6.0).children(
            choices
                .into_iter()
                .map(|choice| choice_button(ctx, request, choice, busy)),
        );
        el.style = el.style.w_full().shrink(0.0);
        el
    };
    let mut group = Element::column(Role::Region)
        .with_test_id("perm-choices")
        .with_label("Permission choices")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        );
    if !extra.is_empty() {
        group = group.child(row(extra));
    }
    group.child(row(main))
}

fn scope_note(ctx: &RenderCtx<'_>, project: Option<&str>) -> Element {
    let tokens = ctx.tokens;
    let base = TextStyle {
        font: FontKind::Sans,
        size: 11.5,
        weight: FontWeight::Regular,
        line_height: 1.4,
        color: tokens.text_muted,
        align: TextAlign::Left,
        wrap: true,
    };
    let strong = TextStyle {
        weight: FontWeight::Medium,
        color: tokens.text_secondary,
        ..base
    };
    let Some(project) = project else {
        return Element::rich_text(RichText::new(
            &base,
            vec![
                TextSpan::new("No workspace is set here, so ", &base),
                TextSpan::new("Always allow", &strong),
                TextSpan::new(" only lasts for this session.", &base),
            ],
        ));
    };
    let hovered = ctx.is_hovered("perm-settings-link");
    let focused = ctx.is_focused("perm-settings-link");
    let link_style = TextStyle {
        font: FontKind::Sans,
        size: 11.5,
        weight: FontWeight::Regular,
        line_height: 1.4,
        color: if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        align: TextAlign::Left,
        wrap: false,
    };
    let mut link_span = TextSpan::new("Settings → Approvals", &link_style);
    link_span.underline = true;
    let mut link = Element::row(Role::Button)
        .with_test_id("perm-settings-link")
        .with_label("Settings → Approvals")
        .with_action(UiAction::OpenSettings(SettingsSection::Approvals))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(Element::rich_text(RichText::new(
            &link_style,
            vec![link_span],
        )));
    if focused {
        link = link
            .with_border(Border::new(1.0, tokens.focus_ring))
            .with_radius(3.0);
    }
    let mut note = wrapping_row(4.0)
        .child(
            Element::rich_text(RichText::new(
                &base,
                vec![
                    TextSpan::new("Always allow", &strong),
                    TextSpan::new(
                        format!(" saves this exact action for {project}. Revoke it anytime in "),
                        &base,
                    ),
                ],
            ))
            .with_style(LayoutStyle::default().min_w(0.0).max_w_full()),
        )
        .child(
            hstack(0.0)
                .child(link)
                .child(Element::text(".", TextStyle { wrap: false, ..base })),
        );
    note.style = note.style.w_full().shrink(0.0);
    note
}

pub fn build_permission_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let request = card
        .id
        .strip_prefix("permission:")
        .and_then(|id| ctx.state.pending_permissions.iter().find(|p| p.id == id));
    let Some(request) = request else {
        return base;
    };
    let task = ctx.state.task_by_id(&card.task_id);
    let remembers = ctx.state.can_remember_permission(request);
    let can_allow = pick_rule_option(&request.options).is_some();
    let project = ctx
        .state
        .project_for_request(request)
        .and_then(|id| ctx.state.project_name_for(Some(id)));

    let mut badges = hstack(6.0);
    if !request.kind.is_empty() {
        badges = badges.child(request_mono_pill(tokens, request.kind.as_str()));
    }
    if !request.agent_id.is_empty() {
        badges = badges.child(request_mono_pill(tokens, request.agent_id.as_str()));
    }

    let mut body = roger_kit::scroll_scope(
        roger_kit::scroll_area(ctx.ui, "perm-body", tokens),
        ctx.ui,
        card.id.as_str(),
    )
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(1.0)
                .min_h(0.0)
                .px(22.0)
                .py(20.0)
                .gap(12.0)
                .clip(),
        )
        .child(badges)
        .children(
            should_show_card_header_title(Some(&card.title), Some(&request.title)).then(|| {
            Element::text(
                request.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 15.0,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_test_id("perm-title")
            .with_role(Role::Heading)
            .with_label(format!("Permission request: {}", request.title))
            }),
        );
    if let Some(preview) = preview(ctx, request) {
        body = body.child(preview);
    }
    body = body.child(choices(ctx, request, project.as_deref()));
    if !remembers {
        if option_for_tier(&request.options, PermissionTier::Once).is_some() {
            body = body.child(paragraph(
                "Inside a thread, Roger asks every time. Each choice here allows it once.",
                11.5,
                tokens.text_muted,
                1.4,
            ));
        }
    } else if can_allow {
        body = body.child(scope_note(ctx, project.as_deref()));
    }

    let mut card_el = base
        .child(request_header(
            ctx,
            card,
            ("Permission", tokens.danger),
            Some(request.chat_id.as_str()),
            (active_idx, total),
        ))
        .children(task.and_then(|task| relations_strip(ctx, task, false)))
        .child(divider(tokens))
        .child(body);
    if let Some(task) = task {
        card_el = card_el
            .child(divider(tokens))
            .child(follow_up_dock(ctx, task));
    }
    if let Some(footer) = task.and_then(|task| artifacts_footer(ctx, task)) {
        card_el = card_el.child(divider(tokens)).child(footer);
    }

    // why: Escape denies only from inside the card, so closing something else never answers it.
    let inside = ctx
        .ui
        .focus
        .focused_test_id
        .as_deref()
        .is_some_and(|id| id.starts_with("perm-"));
    if inside && !ctx.state.is_answering_permission(&request.id) {
        let deny = option_for_tier(&request.options, PermissionTier::Deny);
        card_el = card_el.on_escape(
            CardsAction::AnswerPermission {
                permission_id: request.id.clone(),
                tier: PermissionTier::Deny,
                option_id: deny.map(|option| option.option_id.clone()),
            }
            .into(),
        );
    }
    card_el
}
