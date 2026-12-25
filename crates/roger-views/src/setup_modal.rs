use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, ResolvedTokens, Role, SettingsSection,
    SetupStep, Shadow, UiAction,
};
use roger_kit::{
    button_with_kbd, divider, hstack, label, paragraph, spacer, status_dot, ButtonVariant, Tone,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_state::AppState;

pub fn build_setup_modal(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let (title, subtitle) = match state.setup_step {
        SetupStep::Engines => (
            "Connect your AI engines",
            "Roger works with whatever you have on this Mac. Any one of these is enough.",
        ),
        SetupStep::Models => (
            "Choose your models",
            "Roger picks one of these for each kind of work. You can change them in Settings.",
        ),
    };

    let header = build_header(title, subtitle, tokens, hovered_test_id, focused_test_id);
    let body = match state.setup_step {
        SetupStep::Engines => build_engines_body(state, tokens, hovered_test_id, focused_test_id),
        SetupStep::Models => build_models_body(state, tokens, hovered_test_id, focused_test_id),
    };
    let footer = match state.setup_step {
        SetupStep::Engines => build_engines_footer(tokens, hovered_test_id, focused_test_id),
        SetupStep::Models => build_models_footer(tokens, hovered_test_id, focused_test_id),
    };

    let modal = Element::column(Role::Dialog)
        .with_test_id("setup-modal")
        .with_label(title)
        .with_style(LayoutStyle::column().w(640.0).max_w(640.0).clip())
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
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
        .child(body)
        .child(divider(tokens))
        .child(footer);

    Element::column(Role::Region)
        .with_test_id("setup-backdrop")
        .with_label("Setup backdrop")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::fill())
                .align(Align::Center)
                .justify(Justify::Center)
                .p(24.0),
        )
        .with_background(Color::rgba(0.0, 0.0, 0.0, 0.52))
        .with_action(UiAction::CloseSetup)
        .with_cursor(CursorKind::Default)
        .child(modal)
}

fn build_header(
    title: &str,
    subtitle: &str,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let close_hovered = hovered_test_id == Some("setup-close");
    let close_focused = focused_test_id == Some("setup-close");

    let mut close_btn = Element::row(Role::Button)
        .with_test_id("setup-close")
        .with_label("Close setup")
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::CloseSetup)
        .with_focusable(true)
        .with_focused(close_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::X,
            if close_hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            15.0,
        ));

    if close_hovered {
        close_btn = close_btn.with_background(tokens.bg_surface_hover);
    }
    if close_focused {
        close_btn = close_btn.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
        .child(
            label(title, 15.0, FontWeight::SemiBold, tokens.text_strong).with_role(Role::Heading),
        )
        .child(paragraph(subtitle, 12.0, tokens.text_secondary, 1.35));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(18.0, 20.0, 14.0, 20.0))
                .gap(12.0)
                .align(Align::Start)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(text_col)
        .child(close_btn)
}

fn status_pill(text: &str, tone: Tone, use_check: bool, tokens: &ResolvedTokens) -> Element {
    let (bg, border, fg) = tone.colors(tokens);
    let mut el = Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .px(8.0)
                .py(2.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0);
    if use_check {
        el = el.child(Element::icon(IconKind::Check, fg, 11.0));
    } else {
        el = el.child(status_dot(tone, 6.0, tokens));
    }
    el.child(label(text, 11.0, FontWeight::Medium, fg))
}

#[allow(clippy::too_many_arguments)]
fn engine_row(
    name: &str,
    status_text: &str,
    description: &str,
    check_test_id: &str,
    check_message: &str,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let left = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
        .child(
            hstack(8.0)
                .child(label(name, 13.5, FontWeight::SemiBold, tokens.text_strong))
                .child(status_pill(status_text, Tone::Success, false, tokens)),
        )
        .child(paragraph(description, 12.0, tokens.text_secondary, 1.35));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(16.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(left)
        .child(button_with_kbd(
            check_test_id,
            "Check",
            ButtonVariant::Secondary,
            None,
            None,
            None,
            UiAction::Custom(check_message.to_string()),
            hovered_test_id == Some(check_test_id),
            focused_test_id == Some(check_test_id),
            tokens,
        ))
}

fn other_tool_row(
    name: &str,
    status_text: &str,
    tone: Tone,
    use_check: bool,
    description: &str,
    action_btn: Option<Element>,
    tokens: &ResolvedTokens,
) -> Element {
    let left = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
        .child(
            hstack(8.0)
                .child(label(name, 12.5, FontWeight::SemiBold, tokens.text_strong))
                .child(status_pill(status_text, tone, use_check, tokens)),
        )
        .child(paragraph(description, 11.5, tokens.text_secondary, 1.35));

    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(14.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(left);
    if let Some(btn) = action_btn {
        row = row.child(btn);
    }
    row
}

fn build_engines_body(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let other_hovered = hovered_test_id == Some("setup-other-tools");
    let other_focused = focused_test_id == Some("setup-other-tools");
    let other_text = if state.setup_other_tools_open {
        "▾ Other tools"
    } else {
        "▸ Other tools"
    };

    let mut other_toggle = Element::row(Role::Button)
        .with_test_id("setup-other-tools")
        .with_label("Other tools")
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleSetupOtherTools)
        .with_focusable(true)
        .with_focused(other_focused)
        .with_selected(state.setup_other_tools_open)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            other_text,
            12.0,
            FontWeight::Medium,
            if other_hovered || state.setup_other_tools_open {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if other_hovered {
        other_toggle = other_toggle.with_background(tokens.bg_surface_hover);
    }
    if other_focused {
        other_toggle = other_toggle.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let gap = if state.setup_other_tools_open {
        10.0
    } else {
        14.0
    };

    let mut body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(20.0, 16.0))
                .gap(gap)
                .min_h(260.0),
        )
        .child(engine_row(
            "Claude Code",
            "Connected",
            "Uses your Claude subscription.",
            "setup-check-claude",
            "Claude Code: Connected",
            tokens,
            hovered_test_id,
            focused_test_id,
        ))
        .child(divider(tokens))
        .child(engine_row(
            "Antigravity",
            "Connected",
            "Uses your Google Antigravity CLI.",
            "setup-check-antigravity",
            "Antigravity: Connected",
            tokens,
            hovered_test_id,
            focused_test_id,
        ))
        .child(divider(tokens))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(other_toggle),
        );

    if state.setup_other_tools_open {
        body = body
            .child(other_tool_row(
                "Git",
                "Ready · git version 2.54.0 (Apple Git-157)",
                Tone::Success,
                true,
                "Tracks changes and runs isolated worktrees for coding chats.",
                None,
                tokens,
            ))
            .child(divider(tokens))
            .child(other_tool_row(
                "Node.js",
                "Ready · v26.15.1",
                Tone::Success,
                true,
                "Runs most MCP servers and the browser tool.",
                None,
                tokens,
            ))
            .child(divider(tokens))
            .child(other_tool_row(
                "GitHub CLI",
                "Not signed in",
                Tone::Warning,
                false,
                "Shows open and merged pull requests on chats.",
                Some(button_with_kbd(
                    "setup-gh-signin",
                    "Sign in",
                    ButtonVariant::Secondary,
                    Some(IconKind::ExternalLink),
                    None,
                    None,
                    UiAction::Custom("Sign in to GitHub CLI".to_string()),
                    hovered_test_id == Some("setup-gh-signin"),
                    focused_test_id == Some("setup-gh-signin"),
                    tokens,
                )),
                tokens,
            ))
            .child(divider(tokens))
            .child(other_tool_row(
                "Cloudflare Tunnel",
                "Not installed",
                Tone::Muted,
                false,
                "Optional tunnel to reach Roger from the internet.",
                Some(button_with_kbd(
                    "setup-cf-install",
                    "Install",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Install Cloudflare Tunnel".to_string()),
                    hovered_test_id == Some("setup-cf-install"),
                    focused_test_id == Some("setup-cf-install"),
                    tokens,
                )),
                tokens,
            ));
    }

    body
}

fn build_engines_footer(
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(20.0, 14.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "setup-later",
            "Set up later",
            ButtonVariant::Ghost,
            None,
            None,
            None,
            UiAction::CloseSetup,
            hovered_test_id == Some("setup-later"),
            focused_test_id == Some("setup-later"),
            tokens,
        ))
        .child(spacer())
        .child(button_with_kbd(
            "setup-recheck",
            "Re-check",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            None,
            None,
            UiAction::Custom("Re-checked AI engines".to_string()),
            hovered_test_id == Some("setup-recheck"),
            focused_test_id == Some("setup-recheck"),
            tokens,
        ))
        .child(button_with_kbd(
            "setup-choose-models",
            "Choose models",
            ButtonVariant::Primary,
            None,
            None,
            None,
            UiAction::OpenSetup(SetupStep::Models),
            hovered_test_id == Some("setup-choose-models"),
            focused_test_id == Some("setup-choose-models"),
            tokens,
        ))
}

fn preset_pill(
    test_id: &str,
    name: &str,
    active: bool,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = hovered_test_id == Some(test_id);
    let focused = focused_test_id == Some(test_id);

    let fg = if active {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };

    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(12.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(7.0)
        .with_action(UiAction::SelectModelPreset(name.to_string()))
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            name,
            12.0,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            fg,
        ));

    if active {
        el = el.with_background(tokens.bg_surface_active);
    } else if hovered {
        el = el.with_background(tokens.bg_surface_hover);
    }

    if focused {
        el = el.with_border(Border::new(1.5, tokens.focus_ring));
    } else if active {
        el = el.with_border(Border::new(1.0, tokens.border_medium));
    }

    el
}

fn model_routing_tiers(
    preset: &str,
) -> [(&'static str, &'static str, &'static str, &'static str); 6] {
    if preset.eq_ignore_ascii_case("Claude") {
        [
            (
                "Dispatcher (Roger)",
                "Reads each request and starts the right thread.",
                "Claude Haiku 5.5",
                "Low",
            ),
            (
                "Specs & complex work",
                "Plans, architecture, and complex bug fixes.",
                "Claude Opus 5.5",
                "High",
            ),
            (
                "Build lead",
                "Writes and ships code, with or without a plan.",
                "Claude Sonnet 5.5",
                "Medium",
            ),
            (
                "Fast & queries",
                "Lookups, status checks, and read-only audits.",
                "Claude Haiku 5.5",
                "Low",
            ),
            (
                "Chat model",
                "Slack questions and writing people read.",
                "Claude Sonnet 5.5",
                "Medium",
            ),
            (
                "3D modeling",
                "3D assets, meshes, geometry, and procedural scenes.",
                "Claude Opus 5.5",
                "High",
            ),
        ]
    } else if preset.eq_ignore_ascii_case("Gemini") {
        [
            (
                "Dispatcher (Roger)",
                "Reads each request and starts the right thread.",
                "Gemini Flash",
                "Low",
            ),
            (
                "Specs & complex work",
                "Plans, architecture, and complex bug fixes.",
                "Gemini Pro",
                "High",
            ),
            (
                "Build lead",
                "Writes and ships code, with or without a plan.",
                "Gemini Pro",
                "Medium",
            ),
            (
                "Fast & queries",
                "Lookups, status checks, and read-only audits.",
                "Gemini Flash",
                "Low",
            ),
            (
                "Chat model",
                "Slack questions and writing people read.",
                "Gemini Flash",
                "Medium",
            ),
            (
                "3D modeling",
                "3D assets, meshes, geometry, and procedural scenes.",
                "Gemini Pro",
                "High",
            ),
        ]
    } else {
        [
            (
                "Dispatcher (Roger)",
                "Reads each request and starts the right thread.",
                "Claude Haiku 5.5",
                "Medium",
            ),
            (
                "Specs & complex work",
                "Plans, architecture, and complex bug fixes.",
                "Claude Opus 5.5",
                "High",
            ),
            (
                "Build lead",
                "Writes and ships code, with or without a plan.",
                "Gemini Pro",
                "High",
            ),
            (
                "Fast & queries",
                "Lookups, status checks, and read-only audits.",
                "Gemini Flash",
                "Low",
            ),
            (
                "Chat model",
                "Slack questions and writing people read.",
                "Claude Sonnet 5.5",
                "Medium",
            ),
            (
                "3D modeling",
                "3D assets, meshes, geometry, and procedural scenes.",
                "Gemini Pro",
                "High",
            ),
        ]
    }
}

fn select_chip_button(
    test_id: String,
    text: &str,
    width: f32,
    fg: Color,
    action: UiAction,
    hovered_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = hovered_test_id == Some(test_id.as_str());
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .w(width)
                .h(26.0)
                .px(9.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(
            1.0,
            if hovered {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(7.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(text, 11.5, FontWeight::Medium, fg))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0))
}

fn build_models_body(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let top_note = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(12.0, 8.0))
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(label(
            "Showing models from Claude Code & Antigravity.",
            12.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(button_with_kbd(
            "setup-add-engine",
            "Add an engine",
            ButtonVariant::Secondary,
            None,
            None,
            None,
            UiAction::OpenSetup(SetupStep::Engines),
            hovered_test_id == Some("setup-add-engine"),
            focused_test_id == Some("setup-add-engine"),
            tokens,
        ));

    let preset_group = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .p(2.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(9.0)
        .child(preset_pill(
            "model-preset-claude",
            "Claude",
            state.model_preset.eq_ignore_ascii_case("Claude"),
            hovered_test_id,
            focused_test_id,
            tokens,
        ))
        .child(preset_pill(
            "model-preset-gemini",
            "Gemini",
            state.model_preset.eq_ignore_ascii_case("Gemini"),
            hovered_test_id,
            focused_test_id,
            tokens,
        ))
        .child(preset_pill(
            "model-preset-hybrid",
            "Hybrid",
            state.model_preset.eq_ignore_ascii_case("Hybrid"),
            hovered_test_id,
            focused_test_id,
            tokens,
        ));

    let preset_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(2.0))
                .child(label("Preset", 13.0, FontWeight::SemiBold, tokens.text_strong))
                .child(label(
                    "Switch all six models at once.",
                    11.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        )
        .child(spacer())
        .child(preset_group);

    let mut rows = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));

    let model_choices = [
        "Claude Haiku 5.5",
        "Claude Sonnet 5.5",
        "Claude Opus 5.5",
        "Gemini Flash",
        "Gemini Pro",
    ];
    for (idx, (tier_label, tier_desc, default_model, default_effort)) in
        model_routing_tiers(&state.model_preset).into_iter().enumerate()
    {
        let tier_key = format!("tier-{idx}");
        let model_key = format!("setup-model-{idx}");
        let active_model = match state.provider_model_idx.get(&model_key).copied() {
            Some(sel) => model_choices[sel % model_choices.len()],
            None => default_model,
        };
        let active_effort = state
            .setup_effort_overrides
            .get(&tier_key)
            .map(String::as_str)
            .unwrap_or(default_effort);

        let left = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0))
            .child(label(
                tier_label,
                12.5,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(label(
                tier_desc,
                11.0,
                FontWeight::Regular,
                tokens.text_secondary,
            ));

        let right = hstack(6.0)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
            .child(select_chip_button(
                format!("setup-tier-model-{idx}"),
                active_model,
                158.0,
                tokens.text_primary,
                UiAction::CycleProviderModel(model_key),
                hovered_test_id,
                tokens,
            ))
            .child(select_chip_button(
                format!("setup-tier-effort-{idx}"),
                active_effort,
                78.0,
                tokens.text_secondary,
                UiAction::CycleSetupEffort(tier_key),
                hovered_test_id,
                tokens,
            ));

        rows = rows.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(12.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .shrink(0.0),
                )
                .child(left)
                .child(right),
        );
    }

    let bottom_note = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            "Fallback models for when a provider hits its limit are in Settings.",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(button_with_kbd(
            "setup-open-settings",
            "Open Settings",
            ButtonVariant::Ghost,
            None,
            None,
            None,
            UiAction::OpenSettings(SettingsSection::Providers),
            hovered_test_id == Some("setup-open-settings"),
            focused_test_id == Some("setup-open-settings"),
            tokens,
        ));

    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().p(20.0).gap(12.0))
        .child(top_note)
        .child(preset_row)
        .child(divider(tokens))
        .child(rows)
        .child(divider(tokens))
        .child(bottom_note)
}

fn build_models_footer(
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(20.0, 14.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "setup-back",
            "Back",
            ButtonVariant::Ghost,
            None,
            None,
            None,
            UiAction::OpenSetup(SetupStep::Engines),
            hovered_test_id == Some("setup-back"),
            focused_test_id == Some("setup-back"),
            tokens,
        ))
        .child(spacer())
        .child(button_with_kbd(
            "setup-use-recommended",
            "Use recommended",
            ButtonVariant::Secondary,
            None,
            None,
            None,
            UiAction::SelectModelPreset("Hybrid".to_string()),
            hovered_test_id == Some("setup-use-recommended"),
            focused_test_id == Some("setup-use-recommended"),
            tokens,
        ))
        .child(button_with_kbd(
            "setup-save",
            "Save",
            ButtonVariant::Primary,
            None,
            None,
            None,
            UiAction::CloseSetup,
            hovered_test_id == Some("setup-save"),
            focused_test_id == Some("setup-save"),
            tokens,
        ))
}
