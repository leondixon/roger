use super::head::{artifacts_footer, request_head};
use crate::features::status_chips::relations_strip;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, FontKind, FontWeight, IconKind, PermissionTier, Role, SettingsSection,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::{
    badge, button_with_kbd, diff_view, divider, hstack, label, paragraph, ButtonVariant, Tone,
};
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
                .with_test_id("perm-preview-code")
                .with_label("Requested action")
                .with_value(shown.clone())
                .with_style(LayoutStyle::column().w_full().p(10.0).shrink(0.0).clip())
                .with_background(tokens.bg_surface_hover)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(8.0)
                .child(Element::text(
                    shown,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                )),
        );
        if lines > PREVIEW_MAX_LINES {
            let toggle_label = if expanded {
                "Show less".to_string()
            } else {
                format!("Show all {lines} lines")
            };
            block = block.child(hstack(0.0).child(button_with_kbd(
                "perm-preview-toggle",
                toggle_label,
                ButtonVariant::Ghost,
                None,
                None,
                None,
                CardsAction::TogglePreview(request.id.clone()).into(),
                ctx.is_hovered("perm-preview-toggle"),
                ctx.is_focused("perm-preview-toggle"),
                tokens,
            )));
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
    variant: ButtonVariant,
    icon: IconKind,
    kbd: Option<&'a str>,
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
    let button = button_with_kbd(
        &choice.id,
        choice.label,
        choice.variant,
        Some(choice.icon),
        None,
        choice.kbd,
        action.into(),
        ctx.is_hovered(&choice.id),
        ctx.is_focused(&choice.id),
        ctx.tokens,
    )
    .with_disabled(busy);
    let button = match choice.tooltip {
        Some(tooltip) => button.with_tooltip(tooltip),
        None => button,
    };
    if busy {
        button.with_effects(0.5, 0.0, 0.0)
    } else {
        button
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
            variant: ButtonVariant::Primary,
            icon: IconKind::Check,
            kbd: Some("↵"),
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
            variant: if primary {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            icon: IconKind::Clock,
            kbd: primary.then_some("↵"),
            tooltip: Some("Don’t ask again for this exact action until Roger restarts".into()),
            tier: PermissionTier::Session,
            option_id: None,
        });
        main.push(Choice {
            id: "perm-always".into(),
            label: "Always allow",
            variant: ButtonVariant::Secondary,
            icon: IconKind::Refresh,
            kbd: Some(if project.is_some() {
                "always"
            } else {
                "session"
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
                variant: if kind == PermissionTier::Deny {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Secondary
                },
                icon: match kind {
                    PermissionTier::Deny => IconKind::X,
                    PermissionTier::Always => IconKind::Refresh,
                    PermissionTier::Once | PermissionTier::Session => IconKind::Check,
                },
                kbd: None,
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
        variant: if ctx.is_hovered("perm-deny") {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Ghost
        },
        icon: IconKind::X,
        kbd: Some("⎋"),
        tooltip: provider_name(deny, "Deny"),
        tier: PermissionTier::Deny,
        option_id: deny.map(|option| option.option_id.as_str()),
    });

    let row = |choices: Vec<Choice<'_>>| {
        hstack(8.0).children(
            choices
                .into_iter()
                .map(|choice| choice_button(ctx, request, choice, busy)),
        )
    };
    let mut group = Element::column(Role::Region)
        .with_test_id("perm-choices")
        .with_label("Permission choices")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
    if !extra.is_empty() {
        group = group.child(row(extra));
    }
    group.child(row(main))
}

fn scope_note(ctx: &RenderCtx<'_>, project: Option<&str>) -> Element {
    let tokens = ctx.tokens;
    let Some(project) = project else {
        return paragraph(
            "No project is set here, so Always allow only lasts for this session.",
            11.5,
            tokens.text_muted,
            1.4,
        );
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(label(
            format!("Always allow saves this exact action for {project}. Revoke it anytime in"),
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(
            label(
                "Settings → Approvals.",
                11.5,
                FontWeight::Medium,
                tokens.accent_text,
            )
            .with_role(Role::Button)
            .with_test_id("perm-settings-link")
            .with_action(UiAction::OpenSettings(SettingsSection::Approvals))
            .with_focusable(true),
        )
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
        badges = badges.child(badge(request.kind.as_str(), Tone::Muted, tokens));
    }
    if !request.agent_id.is_empty() {
        badges = badges.child(badge(request.agent_id.as_str(), Tone::Muted, tokens));
    }

    let mut body = roger_kit::scroll_area(ctx.ui, "perm-body", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(1.0)
                .min_h(0.0)
                .px(22.0)
                .py(18.0)
                .gap(14.0)
                .clip(),
        )
        .child(badges)
        .child(
            Element::text(
                request.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 15.0,
                    weight: FontWeight::Medium,
                    line_height: 1.4,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_test_id("perm-title")
            .with_role(Role::Heading)
            .with_label(format!("Permission request: {}", request.title)),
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
        .child(request_head(
            ctx,
            "Permission",
            task,
            Some(request.chat_id.as_str()),
            &request.title,
            (active_idx, total),
        ))
        .children(task.and_then(|task| relations_strip(ctx, task, false)))
        .child(divider(tokens))
        .child(body);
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
