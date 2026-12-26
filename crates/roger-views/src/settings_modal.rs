use crate::main_view::RenderCtx;
use roger_core::{
    AccentName, Border, CanvasStyle, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    Rect, ResolvedTokens, Role, SettingsSection, SetupStep, Shadow, TextAlign, TextInputTarget,
    TextStyle, ThemeMode, UiAction,
};
use roger_kit::{
    button_with_kbd, divider, hstack, label, modal, mono_line, paragraph, scroll_area, spacer, status_dot, vstack,
    ButtonVariant, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::AppState;

pub fn build_settings_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let close = Some(UiAction::CloseSettings);
    modal(ctx.ui, "settings-backdrop", ctx.state.settings_open, close, || {
        build_settings_card(ctx)
    })
}

fn build_settings_card(ctx: &RenderCtx<'_>) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let (hovered_test_id, focused_test_id) = (ctx.hovered_test_id, ctx.focused_test_id);
    let header = build_header(tokens, hovered_test_id, focused_test_id);
    let sidebar = build_sidebar(state, tokens, hovered_test_id, focused_test_id);
    let content = build_content_pane(ctx);

    let vertical_divider = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);

    let body = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().grow(1.0).min_h(0.0))
        .child(sidebar)
        .child(vertical_divider)
        .child(content);

    let mut modal_style = LayoutStyle::column().w(840.0).h(696.0).max_w(840.0).clip();
    modal_style.max_height = roger_layout::Dim::Percent(100.0);
    Element::column(Role::Dialog)
        .with_test_id("settings-modal")
        .with_label("Settings")
        .with_style(modal_style)
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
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
}

fn build_header(
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let close_hovered = hovered_test_id == Some("settings-close");
    let close_focused = focused_test_id == Some("settings-close");

    let mut close_btn = Element::row(Role::Button)
        .with_test_id("settings-close")
        .with_label("Close settings")
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::CloseSettings)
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

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(14.0, 18.0, 14.0, 18.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(
            label("Settings", 15.0, FontWeight::SemiBold, tokens.text_strong)
                .with_role(Role::Heading),
        )
        .child(close_btn)
}

fn section_matches_query(sec: SettingsSection, query_lower: &str) -> bool {
    if sec.label().to_ascii_lowercase().contains(query_lower) {
        return true;
    }
    let keywords = match sec {
        SettingsSection::General => {
            "appearance theme light dark system accent color canvas orbit resume threads explainer setup updates cmd enter"
        }
        SettingsSection::Shortcuts => {
            "keyboard keybind custom built-in launcher commands toggle linear"
        }
        SettingsSection::Approvals => {
            "rules permissions always allow revoke session trusted tools"
        }
        SettingsSection::Agents => "acp cli coding claude code custom agent command transport",
        SettingsSection::McpServers => {
            "mcp server model context protocol json stdio http sse playwright sign-in"
        }
        SettingsSection::Providers => {
            "models providers antigravity claude gemini hybrid preset routing effort compute caps cli path"
        }
        SettingsSection::Integrations => {
            "linear slack api key token credentials browser playwright external tools"
        }
    };
    keywords.contains(query_lower)
}

fn build_sidebar(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let search_hovered = hovered_test_id == Some("settings-search");
    let search_focused = focused_test_id == Some("settings-search")
        || state.active_input == TextInputTarget::SettingsSearch;
    let search_border = if search_focused {
        Border::new(1.5, tokens.focus_ring)
    } else if search_hovered {
        Border::new(1.0, tokens.border_medium)
    } else {
        Border::new(1.0, tokens.border_subtle)
    };

    let (search_text, search_color) = if state.settings_search_text.is_empty() {
        ("Search settings", tokens.text_muted)
    } else {
        (state.settings_search_text.as_str(), tokens.text_primary)
    };

    let caret = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(1.5).h(14.0).shrink(0.0))
        .with_background(tokens.accent_color)
        .with_radius(1.0);

    let mut search_box = Element::row(Role::TextBox)
        .with_test_id("settings-search")
        .with_label("Search settings")
        .with_value(state.settings_search_text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .px(11.0)
                .gap(4.0)
                .align(Align::Center)
                .margin(Edges::new(0.0, 0.0, 8.0, 0.0))
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(search_border)
        .with_radius(8.0)
        .with_action(UiAction::FocusInput(TextInputTarget::SettingsSearch))
        .with_focusable(true)
        .with_focused(search_focused)
        .with_cursor(CursorKind::Text);

    if state.settings_search_text.is_empty() {
        if search_focused {
            search_box = search_box.child(caret);
        }
        search_box = search_box.child(label(search_text, 12.5, FontWeight::Regular, search_color));
    } else {
        search_box = search_box.child(label(search_text, 12.5, FontWeight::Regular, search_color));
        if search_focused {
            search_box = search_box.child(caret);
        }
    }

    let mut nav = Element::column(Role::TabList)
        .with_label("Settings sections")
        .with_style(
            LayoutStyle::column()
                .w(208.0)
                .h_full()
                .padding(Edges::xy(10.0, 12.0))
                .gap(3.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .child(search_box);

    let query_lower = state.settings_search_text.trim().to_ascii_lowercase();
    let mut matched_any = false;

    for sec in SettingsSection::ALL {
        if !query_lower.is_empty() && !section_matches_query(sec, &query_lower) {
            continue;
        }
        matched_any = true;
        let tid = format!("settings-nav-{}", sec.id());
        let selected = state.settings_section == sec;
        let hovered = hovered_test_id == Some(tid.as_str());
        let focused = focused_test_id == Some(tid.as_str());

        let icon_kind = match sec {
            SettingsSection::General => IconKind::Settings,
            SettingsSection::Shortcuts => IconKind::Terminal,
            SettingsSection::Approvals => IconKind::Check,
            SettingsSection::Agents => IconKind::Sparkle,
            SettingsSection::McpServers => IconKind::Database,
            SettingsSection::Providers => IconKind::Cpu,
            SettingsSection::Integrations => IconKind::Layers,
        };

        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };

        let mut item = Element::row(Role::Tab)
            .with_test_id(tid)
            .with_label(sec.label())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(8.0)
            .with_action(UiAction::SelectSettingsSection(sec))
            .with_focusable(true)
            .with_focused(focused)
            .with_selected(selected)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(icon_kind, fg, 14.0))
            .child(label(sec.label(), 13.0, FontWeight::Medium, fg));

        if selected {
            item = item.with_background(tokens.bg_surface_active);
        } else if hovered {
            item = item.with_background(tokens.bg_surface_hover);
        }
        if focused {
            item = item.with_border(Border::new(1.5, tokens.focus_ring));
        } else if selected {
            item = item.with_border(Border::new(1.0, tokens.border_subtle));
        }

        nav = nav.child(item);
    }

    if !matched_any {
        nav = nav.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(8.0).py(6.0).shrink(0.0))
                .child(label(
                    "No matching sections",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }

    nav
}

fn build_content_pane(ctx: &RenderCtx<'_>) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let (hovered_test_id, focused_test_id) = (ctx.hovered_test_id, ctx.focused_test_id);
    let gap = match state.settings_section {
        SettingsSection::General => 8.0,
        SettingsSection::McpServers => 8.0,
        SettingsSection::Agents | SettingsSection::Providers => 10.0,
        _ => 12.0,
    };

    let scroll_id = format!("settings-scroll-{}", state.settings_section.id());
    let base = scroll_area(ctx.ui, &scroll_id, tokens)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .padding(Edges::new(18.0, 26.0, 14.0, 26.0))
                .gap(gap)
                .clip(),
        );

    let section = match state.settings_section {
        SettingsSection::General => {
            build_general_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::Shortcuts => {
            build_shortcuts_section(base, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::Approvals => {
            build_approvals_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::Agents => {
            build_agents_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::McpServers => {
            build_mcp_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::Providers => {
            build_providers_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
        SettingsSection::Integrations => {
            build_integrations_section(base, state, tokens, hovered_test_id, focused_test_id)
        }
    };

    Element::column(Role::TabPanel)
        .with_test_id("settings-content")
        .with_label(state.settings_section.label())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .clip(),
        )
        .child(section)
}

fn section_header(title: &str, subtitle: &str, tokens: &ResolvedTokens) -> Element {
    vstack(4.0)
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
        .child(
            label(title, 15.0, FontWeight::SemiBold, tokens.text_strong).with_role(Role::Heading),
        )
        .child(paragraph(subtitle, 12.0, tokens.text_secondary, 1.4))
}

fn section_header_with_action(
    title: &str,
    subtitle: &str,
    action: Element,
    tokens: &ResolvedTokens,
) -> Element {
    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
        .child(
            label(title, 15.0, FontWeight::SemiBold, tokens.text_strong).with_role(Role::Heading),
        )
        .child(paragraph(subtitle, 12.0, tokens.text_secondary, 1.4));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .align(Align::Start)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(text_col)
        .child(action)
}

fn setting_row(title: &str, desc: &str, control: Element, tokens: &ResolvedTokens) -> Element {
    let text_col = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .max_w(350.0)
                .gap(3.0),
        )
        .child(label(
            title,
            13.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(paragraph(desc, 11.5, tokens.text_secondary, 1.4));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .py(14.0)
                .gap(16.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(text_col)
        .child(control)
}

fn compact_setting_row(
    title: &str,
    desc: &str,
    control: Element,
    tokens: &ResolvedTokens,
) -> Element {
    let text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0))
        .child(label(title, 12.0, FontWeight::Medium, tokens.text_strong))
        .child(label(desc, 11.0, FontWeight::Regular, tokens.text_secondary));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .child(text_col)
        .child(control)
}

fn segmented_control(items: Vec<Element>, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .p(2.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .children(items)
}

#[allow(clippy::too_many_arguments)]
fn segment_button(
    test_id: &str,
    text: &str,
    swatch: Option<Color>,
    active: bool,
    action: UiAction,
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
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer);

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

    if let Some(color) = swatch {
        el = el.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                .with_background(color)
                .with_radius(4.0),
        );
    }

    el.child(label(
        text,
        12.0,
        if active {
            FontWeight::SemiBold
        } else {
            FontWeight::Medium
        },
        fg,
    ))
}

fn switch_md(checked: bool, tokens: &ResolvedTokens) -> Element {
    let track_bg = if checked {
        tokens.accent_color
    } else {
        tokens.bg_surface_active
    };
    let thumb_bg = if checked {
        tokens.text_on_accent
    } else {
        tokens.text_secondary
    };
    let thumb_left = if checked { 19.0 } else { 3.0 };

    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(34.0).h(18.0).shrink(0.0))
        .with_background(track_bg)
        .with_radius(9.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().absolute(Rect::new(thumb_left, 3.0, 12.0, 12.0)))
                .with_background(thumb_bg)
                .with_radius(6.0),
        )
}

fn setting_switch(
    test_id: &str,
    aria_label: &str,
    checked: bool,
    setting_key: &str,
    focused_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let focused = focused_test_id == Some(test_id);
    let mut el = switch_md(checked, tokens)
        .with_test_id(test_id)
        .with_role(Role::Switch)
        .with_label(aria_label)
        .with_action(UiAction::ToggleSettingBool(setting_key.to_string()))
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(checked)
        .with_checked(Some(checked))
        .with_cursor(CursorKind::Pointer);
    if focused {
        el = el.with_border(Border::new(1.5, tokens.focus_ring));
    }
    el
}

fn surface_card(tokens: &ResolvedTokens, gap: f32) -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().p(14.0).gap(gap).shrink(0.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(10.0)
}

fn compact_surface_card(tokens: &ResolvedTokens, pad: f32, gap: f32) -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().p(pad).gap(gap).shrink(0.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(10.0)
}

fn dark_input_box(
    text: &str,
    is_value: bool,
    width: Option<f32>,
    height: f32,
    tokens: &ResolvedTokens,
) -> Element {
    let mut style = LayoutStyle::row()
        .h(height)
        .px(10.0)
        .align(Align::Center);
    if let Some(w) = width {
        style = style.w(w).shrink(0.0);
    } else {
        style = style.grow(1.0).min_w(0.0);
    }
    let color = if is_value {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    Element::row(Role::TextBox)
        .with_label(text)
        .with_style(style)
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(label(text, 12.0, FontWeight::Regular, color))
}

#[allow(clippy::too_many_arguments)]
fn cycle_select_button(
    test_id: &str,
    aria_label: &str,
    value_text: &str,
    width: f32,
    height: f32,
    action: UiAction,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = hovered_test_id == Some(test_id);
    let focused = focused_test_id == Some(test_id);
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(aria_label)
        .with_value(value_text)
        .with_style(
            LayoutStyle::row()
                .w(width)
                .h(height)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_composer
        })
        .with_border(Border::new(
            if focused { 1.5 } else { 1.0 },
            if focused {
                tokens.focus_ring
            } else if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            value_text,
            12.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0))
}

fn shortcut_kbd_chip(text: &str, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 2.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_selected)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 1.25,
                color: tokens.text_primary.with_alpha(0.9),
                align: TextAlign::Center,
                wrap: false,
            },
        ))
}

fn dot_status_pill(text: &str, tone: Tone, tokens: &ResolvedTokens) -> Element {
    let (bg, border, fg) = tone.colors(tokens);
    Element::row(Role::Badge)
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
        .with_radius(999.0)
        .child(status_dot(tone, 6.0, tokens))
        .child(label(text, 11.0, FontWeight::Medium, fg))
}

fn check_status_pill(text: &str, tone: Tone, tokens: &ResolvedTokens) -> Element {
    let (bg, border, fg) = tone.colors(tokens);
    Element::row(Role::Badge)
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
        .with_radius(999.0)
        .child(Element::icon(IconKind::Check, fg, 11.0))
        .child(label(text, 11.0, FontWeight::Medium, fg))
}

fn form_row(field_label: &str, label_w: f32, control: Element, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w(label_w).align(Align::Center).shrink(0.0))
                .child(label(
                    field_label,
                    11.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        )
        .child(control)
}

fn build_general_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let theme_control = segmented_control(
        vec![
            segment_button(
                "setting-theme-system",
                "System",
                None,
                state.theme_system,
                UiAction::SetThemeSystem,
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-theme-light",
                "Light",
                None,
                !state.theme_system && state.theme == ThemeMode::Light,
                UiAction::SetTheme(ThemeMode::Light),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-theme-dark",
                "Dark",
                None,
                !state.theme_system && state.theme == ThemeMode::Dark,
                UiAction::SetTheme(ThemeMode::Dark),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
        ],
        tokens,
    );

    let accent_control = segmented_control(
        vec![
            segment_button(
                "setting-accent-indigo",
                "Indigo",
                Some(Color::from_rgba8(0x5e, 0x6a, 0xd2, 0xff)),
                state.accent == AccentName::Indigo,
                UiAction::SetAccent(AccentName::Indigo),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-accent-blue",
                "Blue",
                Some(Color::from_rgba8(0x25, 0x84, 0xf4, 0xff)),
                state.accent == AccentName::Blue,
                UiAction::SetAccent(AccentName::Blue),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-accent-graphite",
                "Graphite",
                Some(Color::from_rgba8(0x8e, 0x8e, 0x93, 0xff)),
                state.accent == AccentName::Graphite,
                UiAction::SetAccent(AccentName::Graphite),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-accent-amber",
                "Amber",
                Some(Color::from_rgba8(0xd9, 0x9b, 0x52, 0xff)),
                state.accent == AccentName::Amber,
                UiAction::SetAccent(AccentName::Amber),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
        ],
        tokens,
    );

    let canvas_control = segmented_control(
        vec![
            segment_button(
                "setting-canvas-network",
                "Network",
                None,
                state.canvas_style == CanvasStyle::Network,
                UiAction::SetCanvasStyle(CanvasStyle::Network),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-canvas-classic",
                "Classic",
                None,
                state.canvas_style == CanvasStyle::Classic,
                UiAction::SetCanvasStyle(CanvasStyle::Classic),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-canvas-orbit25",
                "2.5D",
                None,
                state.canvas_style == CanvasStyle::Orbit25,
                UiAction::SetCanvasStyle(CanvasStyle::Orbit25),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "setting-canvas-orbit25light",
                "2.5D Light",
                None,
                state.canvas_style == CanvasStyle::Orbit25Light,
                UiAction::SetCanvasStyle(CanvasStyle::Orbit25Light),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
        ],
        tokens,
    );

    let rows = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(setting_row(
            "Theme",
            "Follow your system appearance, or pin light or dark.",
            theme_control,
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Accent color",
            "Used for primary buttons, focus rings, and selection.",
            accent_control,
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Orchestrator canvas",
            "Show the live Repo Domain Network, Roger's classic orbiting crew, or your repos as planets in 2.5D, full or light.",
            canvas_control,
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Resume threads after a restart",
            "Threads that were working when Roger closed or restarted carry on by themselves.",
            setting_switch(
                "setting-toggle-auto-resume",
                "Resume threads after a restart",
                state.auto_resume_threads,
                "auto_resume_threads",
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Auto-generate plan explainer videos",
            "Automatically render a short narrated infographic video in the background whenever an initial Plan Card is returned.",
            setting_switch(
                "setting-toggle-plan-explainer",
                "Auto-generate plan explainer videos",
                state.auto_plan_explainer,
                "auto_plan_explainer",
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Setup & updates",
            "Check the tools Roger needs on this computer, and look for a new version of Roger.",
            button_with_kbd(
                "setting-open-setup",
                "Open setup",
                ButtonVariant::Secondary,
                None,
                None,
                None,
                UiAction::OpenSetup(SetupStep::Engines),
                hovered_test_id == Some("setting-open-setup"),
                focused_test_id == Some("setting-open-setup"),
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Send with ⌘ + Enter",
            "When on, Enter adds a new line and the shortcut sends.",
            setting_switch(
                "setting-toggle-cmd-enter",
                "Send with Command+Enter",
                state.send_with_cmd_enter,
                "send_with_cmd_enter",
                focused_test_id,
                tokens,
            ),
            tokens,
        ));

    base.child(section_header(
        "General",
        "Appearance, input, and how threads recover.",
        tokens,
    ))
    .child(rows)
}

fn build_shortcuts_section(
    base: Element,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let custom_card = surface_card(tokens, 8.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .shrink(0.0),
                )
                .child(
                    hstack(8.0)
                        .child(Element::icon(IconKind::Terminal, tokens.text_primary, 14.0))
                        .child(label(
                            "Custom shortcuts",
                            13.0,
                            FontWeight::SemiBold,
                            tokens.text_strong,
                        )),
                )
                .child(button_with_kbd(
                    "setting-add-shortcut",
                    "Add shortcut",
                    ButtonVariant::Secondary,
                    Some(IconKind::Plus),
                    None,
                    None,
                    UiAction::Custom("Add custom shortcut".to_string()),
                    hovered_test_id == Some("setting-add-shortcut"),
                    focused_test_id == Some("setting-add-shortcut"),
                    tokens,
                )),
        )
        .child(paragraph(
            "Give app actions your own shortcuts. Click any shortcut to rebind it.",
            11.5,
            tokens.text_secondary,
            1.35,
        ))
        .child(paragraph(
            "No custom shortcuts yet. Click \"Add shortcut\" to create one.",
            11.5,
            tokens.text_muted,
            1.35,
        ));

    let entries = [
        ("New request", "Jump to the launcher", "⌘N"),
        (
            "Search & commands",
            "Search threads and run commands",
            "⌘K",
        ),
        (
            "Toggle threads",
            "Show or hide the threads panel",
            "⌘\\",
        ),
        (
            "Toggle Linear issues",
            "Show or hide the Linear panel",
            "⌘⇧\\",
        ),
        ("Stop Roger's reply", "Threads keep going", "⌘."),
        ("Settings", "Open Settings", "⌘,"),
    ];

    let mut builtin_card = surface_card(tokens, 8.0)
        .child(
            hstack(7.0)
                .child(label("⌘", 13.0, FontWeight::Medium, tokens.text_primary))
                .child(label(
                    "Built-in shortcuts",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )),
        )
        .child(paragraph(
            "Standard app shortcuts available throughout Roger.",
            11.5,
            tokens.text_secondary,
            1.35,
        ));

    for (idx, (name, desc, keys)) in entries.iter().enumerate() {
        if idx > 0 {
            builtin_card = builtin_card.child(divider(tokens));
        }
        builtin_card = builtin_card.child(compact_setting_row(
            name,
            desc,
            shortcut_kbd_chip(keys, tokens),
            tokens,
        ));
    }

    base.child(section_header(
        "Shortcuts",
        "Give app actions your own keyboard shortcuts.",
        tokens,
    ))
    .child(custom_card)
    .child(builtin_card)
}

fn build_approvals_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let saved_heading = vstack(2.0)
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .child(label(
            "Saved approvals",
            13.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(paragraph(
            "\"Always allow\" rules, kept per project. Revoke one to be asked again.",
            11.5,
            tokens.text_secondary,
            1.35,
        ));

    let active_rules: Vec<(String, String, String)> = if state.connection.is_demo() {
        let demo_rules = [
            (
                "npm-test-pfs",
                "Allow npm test in Pixel Fruit Shop",
                "Pixel Fruit Shop · Always allow",
            ),
            (
                "git-status-workspace",
                "Allow git status across workspace",
                "All projects · Always allow",
            ),
        ];
        demo_rules
            .into_iter()
            .filter(|(id, _, _)| !state.revoked_approvals.iter().any(|revoked| revoked == id))
            .map(|(id, t, s)| (id.to_string(), t.to_string(), s.to_string()))
            .collect()
    } else {
        state
            .pending_approvals
            .iter()
            .filter(|a| !state.revoked_approvals.iter().any(|revoked| revoked == &a.id))
            .map(|a| {
                let title = if a.summary.is_empty() {
                    a.action.clone()
                } else {
                    a.summary.clone()
                };
                let subtitle = format!("{} · {}", a.source, a.status);
                (a.id.clone(), title, subtitle)
            })
            .collect()
    };

    let saved_body = if active_rules.is_empty() {
        let shield_badge = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(28.0)
                    .h(28.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(7.0)
            .child(Element::icon(IconKind::Check, tokens.text_muted, 14.0));

        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(24.0, 26.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(10.0)
            .child(shield_badge)
            .child(label(
                "No saved approvals yet",
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(
                Element::text(
                    "Choose Always allow on a permission prompt and Roger will stop asking for that exact action in that project.",
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.5,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Center,
                        wrap: true,
                    },
                )
                .with_style(LayoutStyle::default().max_w(380.0)),
            )
    } else {
        let mut card = surface_card(tokens, 0.0);
        for (idx, (id, title, subtitle)) in active_rules.into_iter().enumerate() {
            if idx > 0 {
                card = card.child(divider(tokens));
            }
            let revoke_tid = format!("approval-revoke-{id}");
            let revoke_btn = button_with_kbd(
                &revoke_tid,
                "Revoke",
                ButtonVariant::Secondary,
                None,
                None,
                None,
                UiAction::RevokeApproval(id),
                hovered_test_id == Some(revoke_tid.as_str()),
                focused_test_id == Some(revoke_tid.as_str()),
                tokens,
            );
            card = card.child(setting_row(&title, &subtitle, revoke_btn, tokens));
        }
        card
    };

    let session_block = vstack(4.0)
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
        .child(label(
            "This session",
            13.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(paragraph(
            "\"Allow for this session\" rules. They clear when Roger restarts.",
            11.5,
            tokens.text_secondary,
            1.35,
        ))
        .child(
            paragraph(
                "Nothing allowed for this session. Rules you add with Allow for this session appear here until Roger restarts.",
                11.5,
                tokens.text_muted,
                1.4,
            )
            .with_style(LayoutStyle::default().margin(Edges::new(4.0, 0.0, 0.0, 0.0))),
        );

    base.child(section_header(
        "Approvals",
        "Rules that let agents run trusted tools without asking each time.",
        tokens,
    ))
    .child(saved_heading)
    .child(saved_body)
    .child(session_block)
}

fn build_agents_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let header = section_header_with_action(
        "Agents",
        "ACP and CLI coding agents configured in agents.json.",
        button_with_kbd(
            "agents-refresh",
            "Refresh",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            None,
            None,
            UiAction::Custom("Refreshed agents".to_string()),
            hovered_test_id == Some("agents-refresh"),
            focused_test_id == Some("agents-refresh"),
            tokens,
        ),
        tokens,
    );

    let coding_heading = vstack(1.0)
        .with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0))
        .child(label(
            "Coding agents",
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(label(
            "Enable, disable, or remove agents. Built-in agents can only be disabled.",
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));

    let id_pill = Element::row(Role::Badge)
        .with_label("claude")
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .py(1.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(mono_line("claude", 10.5, tokens.text_muted));

    let acp_pill = Element::row(Role::Badge)
        .with_label("acp")
        .with_style(
            LayoutStyle::row()
                .px(5.0)
                .py(1.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(mono_line("acp", 10.5, tokens.text_muted));

    let claude_focused = focused_test_id == Some("agent-toggle-claude");
    let mut claude_switch = switch_md(state.claude_agent_enabled, tokens)
        .with_test_id("agent-toggle-claude")
        .with_role(Role::Switch)
        .with_label("Enable Claude Code agent")
        .with_action(UiAction::ToggleClaudeAgent)
        .with_focusable(true)
        .with_focused(claude_focused)
        .with_selected(state.claude_agent_enabled)
        .with_checked(Some(state.claude_agent_enabled))
        .with_cursor(CursorKind::Pointer);
    if claude_focused {
        claude_switch = claude_switch.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let claude_status_pill = if state.claude_agent_enabled {
        dot_status_pill("Connected", Tone::Success, tokens)
    } else {
        dot_status_pill("Disabled", Tone::Muted, tokens)
    };

    let agent_card = compact_surface_card(tokens, 11.0, 5.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(7.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Cpu, tokens.text_primary, 14.0))
                .child(label(
                    "Claude Code (ACP)",
                    12.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(id_pill)
                .child(claude_status_pill)
                .child(spacer())
                .child(claude_switch),
        )
        .child(label(
            "Claude Haiku, the only model a sandbox runs.",
            11.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
        .child(
            hstack(6.0)
                .child(acp_pill)
                .child(mono_line("claude-agent-acp", 11.0, tokens.text_muted)),
        );

    let transport_val = Element::row(Role::Region)
        .with_style(LayoutStyle::row().grow(1.0).h(22.0).align(Align::Center))
        .child(label(
            "ACP (JSON-RPC stdio)",
            12.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let add_card = compact_surface_card(tokens, 11.0, 5.0)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                .child(Element::icon(IconKind::Plus, tokens.text_secondary, 13.0))
                .child(
                    vstack(1.0)
                        .child(label(
                            "Add custom ACP agent",
                            12.5,
                            FontWeight::SemiBold,
                            tokens.text_strong,
                        ))
                        .child(label(
                            "Register any ACP-compatible agent by command and arguments.",
                            11.0,
                            FontWeight::Regular,
                            tokens.text_secondary,
                        )),
                ),
        )
        .child(form_row(
            "Agent ID",
            116.0,
            dark_input_box("e.g. codex-acp", false, None, 28.0, tokens),
            tokens,
        ))
        .child(form_row(
            "Display name",
            116.0,
            dark_input_box("e.g. Codex ACP", false, None, 28.0, tokens),
            tokens,
        ))
        .child(form_row("Transport", 116.0, transport_val, tokens))
        .child(form_row(
            "Command",
            116.0,
            dark_input_box("e.g. npx or /usr/local/bin/my-agent", false, None, 28.0, tokens),
            tokens,
        ))
        .child(form_row(
            "Arguments",
            116.0,
            dark_input_box(
                "Space-separated args (e.g. acp --stdio)",
                false,
                None,
                28.0,
                tokens,
            ),
            tokens,
        ))
        .child(form_row(
            "Default model",
            116.0,
            dark_input_box("Optional default model", false, None, 28.0, tokens),
            tokens,
        ))
        .child(form_row(
            "Description",
            116.0,
            dark_input_box("Short description", false, None, 28.0, tokens),
            tokens,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .margin(Edges::new(3.0, 0.0, 0.0, 0.0))
                        .justify(Justify::End)
                        .shrink(0.0),
                )
                .child(button_with_kbd(
                    "agents-add-btn",
                    "Add Agent",
                    ButtonVariant::Primary,
                    Some(IconKind::Plus),
                    None,
                    None,
                    UiAction::Custom("Add custom ACP agent".to_string()),
                    hovered_test_id == Some("agents-add-btn"),
                    focused_test_id == Some("agents-add-btn"),
                    tokens,
                )),
        );

    let mut agents_list = Element::column(Role::List)
        .with_label("Configured coding agents")
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));

    if !state.connection.is_demo() && !state.agents.is_empty() {
        for agent in state.agents.iter().take(5) {
            let id_badge = Element::row(Role::Badge)
                .with_label(agent.id.clone())
                .with_style(
                    LayoutStyle::row()
                        .px(6.0)
                        .py(1.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_composer)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(4.0)
                .child(mono_line(&agent.id, 10.5, tokens.text_muted));

            let transport_text = if agent.transport.is_empty() {
                "cli"
            } else {
                agent.transport.as_str()
            };
            let transport_badge = Element::row(Role::Badge)
                .with_label(transport_text)
                .with_style(
                    LayoutStyle::row()
                        .px(5.0)
                        .py(1.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_composer)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(4.0)
                .child(mono_line(transport_text, 10.5, tokens.text_muted));

            let status_pill = if !agent.enabled {
                dot_status_pill("Disabled", Tone::Muted, tokens)
            } else if agent.available {
                dot_status_pill("Connected", Tone::Success, tokens)
            } else {
                dot_status_pill("Unavailable", Tone::Warning, tokens)
            };

            let cmd_text = agent
                .resolved_command
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&agent.command);
            let mut footer_row = hstack(6.0)
                .child(transport_badge)
                .child(mono_line(cmd_text, 11.0, tokens.text_muted));
            if !agent.default_model.is_empty() {
                footer_row = footer_row
                    .child(label("·", 10.5, FontWeight::Regular, tokens.text_muted))
                    .child(mono_line(&agent.default_model, 10.5, tokens.text_secondary));
            }

            let mut card = compact_surface_card(tokens, 11.0, 5.0)
                .with_test_id(format!("agent-card-{}", agent.id))
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .gap(7.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .child(Element::icon(IconKind::Cpu, tokens.text_primary, 14.0))
                        .child(label(
                            if agent.name.is_empty() {
                                agent.id.as_str()
                            } else {
                                agent.name.as_str()
                            },
                            12.5,
                            FontWeight::SemiBold,
                            tokens.text_strong,
                        ))
                        .child(id_badge)
                        .child(status_pill)
                        .child(spacer()),
                );
            if !agent.description.is_empty() {
                card = card.child(label(
                    &agent.description,
                    11.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ));
            }
            card = card.child(footer_row);
            agents_list = agents_list.child(card);
        }
    } else if !state.connection.is_demo() {
        agents_list = agents_list.child(
            compact_surface_card(tokens, 11.0, 4.0).child(label(
                "No coding agents reported by backend yet.",
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )),
        );
    } else {
        agents_list = agents_list.child(agent_card);
    }

    base.child(header)
        .child(coding_heading)
        .child(agents_list)
        .child(add_card)
}

fn mcp_tab_button(
    test_id: &str,
    text: &str,
    mode: &str,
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

    let mut btn = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(10.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleMcpAddTab(mode.to_string()))
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            text,
            11.5,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            fg,
        ));

    if active {
        btn = btn
            .with_background(tokens.bg_surface_active)
            .with_border(Border::new(1.0, tokens.border_medium));
    } else if hovered {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    if focused {
        btn = btn.with_border(Border::new(1.5, tokens.focus_ring));
    }
    btn
}

fn build_mcp_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let header = section_header_with_action(
        "MCP Servers",
        "Configure MCP servers once and pass them to Claude, Antigravity, and custom ACP agents.",
        button_with_kbd(
            "mcp-refresh",
            "Refresh",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            None,
            None,
            UiAction::Custom("Refreshed MCP servers".to_string()),
            hovered_test_id == Some("mcp-refresh"),
            focused_test_id == Some("mcp-refresh"),
            tokens,
        ),
        tokens,
    );

    let signin_block = vstack(5.0)
        .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
        .child(label(
            "Sign in to MCP servers",
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(paragraph(
            "For MCP servers declared in the chosen project's repo or in Claude's own config: find the ones that need a sign-in, and sign in from your browser.",
            11.0,
            tokens.text_secondary,
            1.35,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(button_with_kbd(
                    "mcp-check-signins",
                    "Check sign-ins",
                    ButtonVariant::Secondary,
                    Some(IconKind::Lock),
                    None,
                    None,
                    UiAction::Custom("Checked MCP sign-ins".to_string()),
                    hovered_test_id == Some("mcp-check-signins"),
                    focused_test_id == Some("mcp-check-signins"),
                    tokens,
                )),
        );

    let configured_heading = vstack(1.0)
        .with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0))
        .child(label(
            "Configured MCP servers",
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(label(
            "Enabled servers are passed to Roger and every thread.",
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));

    let empty_configured = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(20.0, 8.0))
                .gap(3.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(10.0)
        .child(Element::icon(IconKind::Database, tokens.text_muted, 15.0))
        .child(label(
            "No MCP servers configured yet",
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(
            Element::text(
                "Add a server below or import one from your local Claude or Antigravity config.",
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_muted,
                    align: TextAlign::Center,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().max_w(380.0)),
        );

    let quick_setup = vstack(5.0)
        .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
        .child(label(
            "Name of a service, such as Linear",
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(dark_input_box("Linear", false, None, 28.0, tokens))
                .child(button_with_kbd(
                    "mcp-setup-card",
                    "Set up with a card",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Set up MCP server with a card".to_string()),
                    hovered_test_id == Some("mcp-setup-card"),
                    focused_test_id == Some("mcp-setup-card"),
                    tokens,
                )),
        );

    let json_mode = state.mcp_add_mode.eq_ignore_ascii_case("json");
    let tabs = hstack(6.0)
        .child(mcp_tab_button(
            "mcp-tab-form",
            "Form",
            "form",
            !json_mode,
            hovered_test_id,
            focused_test_id,
            tokens,
        ))
        .child(mcp_tab_button(
            "mcp-tab-json",
            "Paste JSON",
            "json",
            json_mode,
            hovered_test_id,
            focused_test_id,
            tokens,
        ));

    let add_body = if json_mode {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
            .child(
                Element::column(Role::CodeBlock)
                    .with_test_id("mcp-json-preview")
                    .with_label("mcpServers JSON")
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(10.0, 6.0))
                            .gap(1.0)
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_composer)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(6.0)
                    .child(mono_line("{ \"mcpServers\": {", 10.5, tokens.text_secondary))
                    .child(mono_line(
                        "  \"playwright\": { \"command\": \"npx\", \"args\": [\"@playwright/mcp\"] }",
                        10.5,
                        tokens.text_primary,
                    ))
                    .child(mono_line("} }", 10.5, tokens.text_secondary)),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().justify(Justify::End).shrink(0.0))
                    .child(button_with_kbd(
                        "mcp-import-json",
                        "Import JSON",
                        ButtonVariant::Primary,
                        Some(IconKind::Plus),
                        None,
                        None,
                        UiAction::ShowToast("Imported MCP servers from JSON".to_string()),
                        hovered_test_id == Some("mcp-import-json"),
                        focused_test_id == Some("mcp-import-json"),
                        tokens,
                    )),
            )
    } else {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
            .child(form_row(
                "Server ID",
                110.0,
                dark_input_box("e.g. playwright", false, None, 26.0, tokens),
                tokens,
            ))
            .child(form_row(
                "Display name",
                110.0,
                dark_input_box("e.g. Playwright MCP", false, None, 26.0, tokens),
                tokens,
            ))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().justify(Justify::End).shrink(0.0))
                    .child(button_with_kbd(
                        "mcp-add-submit",
                        "Add server",
                        ButtonVariant::Primary,
                        Some(IconKind::Plus),
                        None,
                        None,
                        UiAction::ShowToast("Saved MCP server configuration".to_string()),
                        hovered_test_id == Some("mcp-add-submit"),
                        focused_test_id == Some("mcp-add-submit"),
                        tokens,
                    )),
            )
    };

    let add_card = compact_surface_card(tokens, 10.0, 6.0)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                .child(Element::icon(IconKind::Plus, tokens.text_secondary, 13.0))
                .child(
                    vstack(1.0)
                        .child(label(
                            "Add MCP server",
                            12.5,
                            FontWeight::SemiBold,
                            tokens.text_strong,
                        ))
                        .child(label(
                            "Add a stdio, HTTP, or SSE server—or paste a standard mcpServers JSON block.",
                            11.0,
                            FontWeight::Regular,
                            tokens.text_secondary,
                        )),
                ),
        )
        .child(tabs)
        .child(add_body);

    let configured_block = if !state.connection.is_demo() && !state.mcp_servers.is_empty() {
        let mut srv_list = Element::column(Role::List)
            .with_test_id("mcp-servers-list")
            .with_label("Configured MCP servers")
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
        for srv in state.mcp_servers.iter().take(5) {
            let transport_text = if srv.transport.is_empty() {
                "stdio"
            } else {
                srv.transport.as_str()
            };
            let endpoint = if !srv.url.is_empty() {
                srv.url.as_str()
            } else {
                srv.command.as_str()
            };
            let status_pill = if srv.enabled {
                dot_status_pill("Enabled", Tone::Success, tokens)
            } else {
                dot_status_pill("Disabled", Tone::Muted, tokens)
            };
            let transport_badge = Element::row(Role::Badge)
                .with_label(transport_text)
                .with_style(
                    LayoutStyle::row()
                        .px(5.0)
                        .py(1.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_composer)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(4.0)
                .child(mono_line(transport_text, 10.0, tokens.text_muted));

            let row = compact_surface_card(tokens, 9.0, 3.0)
                .with_test_id(format!("mcp-server-{}", srv.id))
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .gap(7.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .child(Element::icon(IconKind::Database, tokens.text_primary, 13.0))
                        .child(label(
                            if srv.name.is_empty() {
                                srv.id.as_str()
                            } else {
                                srv.name.as_str()
                            },
                            12.0,
                            FontWeight::SemiBold,
                            tokens.text_strong,
                        ))
                        .child(transport_badge)
                        .child(spacer())
                        .child(status_pill),
                )
                .child(mono_line(endpoint, 10.5, tokens.text_muted));
            srv_list = srv_list.child(row);
        }
        srv_list
    } else {
        empty_configured
    };

    base.child(header)
        .child(signin_block)
        .child(configured_heading)
        .child(configured_block)
        .child(quick_setup)
        .child(add_card)
}

fn build_providers_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let header = section_header_with_action(
        "Models & Providers",
        "Models are discovered from your local Antigravity and Claude CLIs.",
        button_with_kbd(
            "providers-refresh-models",
            "Refresh models",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            None,
            None,
            UiAction::Custom("Refreshed local models".to_string()),
            hovered_test_id == Some("providers-refresh-models"),
            focused_test_id == Some("providers-refresh-models"),
            tokens,
        ),
        tokens,
    );

    let is_demo = state.connection.is_demo();
    let agy_models = ["Gemini 4 Neon", "Gemini 3 Pro", "Gemini 3 Flash"];
    let agy_perms = ["Default", "Plan first", "Auto-approve safe"];
    let claude_models = ["Claude Haiku 5.5", "Claude Sonnet 5.5", "Claude Opus 5.5"];
    let claude_efforts = ["Medium", "High", "Low"];

    let agy_model_live = if !is_demo && !state.provider_model_idx.contains_key("antigravity-model")
    {
        state
            .settings
            .as_ref()
            .map(|s| s.antigravity_model.as_str())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let agy_model = agy_model_live.unwrap_or(
        agy_models[state
            .provider_model_idx
            .get("antigravity-model")
            .copied()
            .unwrap_or(0)
            % agy_models.len()],
    );
    let agy_perm = agy_perms[state
        .provider_model_idx
        .get("antigravity-permission")
        .copied()
        .unwrap_or(0)
        % agy_perms.len()];
    let claude_model_live = if !is_demo && !state.provider_model_idx.contains_key("claude-model") {
        state
            .settings
            .as_ref()
            .map(|s| s.claude_model.as_str())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let claude_model = claude_model_live.unwrap_or(
        claude_models[state
            .provider_model_idx
            .get("claude-model")
            .copied()
            .unwrap_or(0)
            % claude_models.len()],
    );
    let claude_effort = claude_efforts[state
        .provider_model_idx
        .get("claude-effort")
        .copied()
        .unwrap_or(0)
        % claude_efforts.len()];

    let (agy_cli_text, agy_cli_is_val) = if !is_demo {
        match state
            .settings
            .as_ref()
            .map(|s| s.antigravity_cli_path.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(path) => (path, true),
            None => ("agy", false),
        }
    } else {
        ("agy", false)
    };
    let (claude_cli_text, claude_cli_is_val) = if !is_demo {
        match state
            .settings
            .as_ref()
            .map(|s| s.claude_cli_path.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(path) => (path, true),
            None => ("claude", false),
        }
    } else {
        ("claude", false)
    };

    let (agy_status_label, agy_status_tone) = if !is_demo && !state.agents.is_empty() {
        match state.agents.iter().find(|a| {
            a.id.to_ascii_lowercase().contains("antigravity")
                || a.id.to_ascii_lowercase().contains("agy")
                || a.name.to_ascii_lowercase().contains("antigravity")
        }) {
            Some(a) if a.available && a.enabled => ("Connected", Tone::Success),
            Some(a) if !a.enabled => ("Disabled", Tone::Muted),
            Some(_) => ("Unavailable", Tone::Warning),
            None => ("Connected", Tone::Success),
        }
    } else {
        ("Connected", Tone::Success)
    };
    let (claude_status_label, claude_status_tone) = if !is_demo && !state.agents.is_empty() {
        match state.agents.iter().find(|a| {
            a.id.to_ascii_lowercase().contains("claude")
                || a.name.to_ascii_lowercase().contains("claude")
        }) {
            Some(a) if a.available && a.enabled => ("Connected", Tone::Success),
            Some(a) if !a.enabled => ("Disabled", Tone::Muted),
            Some(_) => ("Unavailable", Tone::Warning),
            None => ("Connected", Tone::Success),
        }
    } else {
        ("Connected", Tone::Success)
    };

    let agy_card = compact_surface_card(tokens, 11.0, 6.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Sparkle, tokens.text_primary, 14.0))
                .child(label(
                    "Antigravity",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(dot_status_pill(agy_status_label, agy_status_tone, tokens))
                .child(spacer())
                .child(button_with_kbd(
                    "provider-check-antigravity",
                    "Check again",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Antigravity: Connected".to_string()),
                    hovered_test_id == Some("provider-check-antigravity"),
                    focused_test_id == Some("provider-check-antigravity"),
                    tokens,
                )),
        )
        .child(divider(tokens))
        .child(compact_setting_row(
            "CLI path",
            "Leave empty to use agy from your PATH.",
            dark_input_box(agy_cli_text, agy_cli_is_val, Some(200.0), 26.0, tokens),
            tokens,
        ))
        .child(divider(tokens))
        .child(compact_setting_row(
            "Default model",
            "Used when no routing tier names a model.",
            cycle_select_button(
                "provider-antigravity-model",
                "Antigravity default model",
                agy_model,
                200.0,
                26.0,
                UiAction::CycleProviderModel("antigravity-model".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(compact_setting_row(
            "Permission mode",
            "Ask before edits and commands, per your permission settings.",
            cycle_select_button(
                "provider-antigravity-permission",
                "Antigravity permission mode",
                agy_perm,
                200.0,
                26.0,
                UiAction::CycleProviderModel("antigravity-permission".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ));

    let claude_card = compact_surface_card(tokens, 11.0, 6.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Cpu, tokens.text_primary, 14.0))
                .child(label(
                    "Claude Code",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(dot_status_pill(
                    claude_status_label,
                    claude_status_tone,
                    tokens,
                ))
                .child(spacer())
                .child(button_with_kbd(
                    "provider-check-claude",
                    "Check again",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Claude Code: Connected".to_string()),
                    hovered_test_id == Some("provider-check-claude"),
                    focused_test_id == Some("provider-check-claude"),
                    tokens,
                )),
        )
        .child(divider(tokens))
        .child(compact_setting_row(
            "CLI path",
            "Leave empty to use claude from your PATH.",
            dark_input_box(claude_cli_text, claude_cli_is_val, Some(200.0), 26.0, tokens),
            tokens,
        ))
        .child(divider(tokens))
        .child(compact_setting_row(
            "Default model",
            "Used when no routing tier names a model.",
            cycle_select_button(
                "provider-claude-model",
                "Claude default model",
                claude_model,
                200.0,
                26.0,
                UiAction::CycleProviderModel("claude-model".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(compact_setting_row(
            "Default effort",
            "Reasoning effort used with this model.",
            cycle_select_button(
                "provider-claude-effort",
                "Claude default effort",
                claude_effort,
                200.0,
                26.0,
                UiAction::CycleProviderModel("claude-effort".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ));

    let preset_picker = segmented_control(
        vec![
            segment_button(
                "providers-preset-claude",
                "Claude",
                None,
                state.model_preset.eq_ignore_ascii_case("Claude"),
                UiAction::SelectModelPreset("Claude".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "providers-preset-gemini",
                "Gemini",
                None,
                state.model_preset.eq_ignore_ascii_case("Gemini"),
                UiAction::SelectModelPreset("Gemini".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            segment_button(
                "providers-preset-hybrid",
                "Hybrid",
                None,
                state.model_preset.eq_ignore_ascii_case("Hybrid"),
                UiAction::SelectModelPreset("Hybrid".to_string()),
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
        ],
        tokens,
    );

    let cap_summary_color = if state.compute_caps_enabled {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };

    let cap_summary_text = if !is_demo {
        let max_cpu = state
            .settings
            .as_ref()
            .map(|s| s.compute_max_cpu_pct)
            .filter(|&v| v > 0)
            .or_else(|| state.compute.as_ref().map(|c| c.max_cpu_pct).filter(|&v| v > 0))
            .unwrap_or(80);
        let max_ram = state
            .settings
            .as_ref()
            .map(|s| s.compute_max_ram_pct)
            .filter(|&v| v > 0)
            .or_else(|| state.compute.as_ref().map(|c| c.max_ram_pct).filter(|&v| v > 0))
            .unwrap_or(85);
        let max_tasks = state
            .settings
            .as_ref()
            .map(|s| s.compute_max_concurrent_tasks)
            .filter(|&v| v > 0)
            .or_else(|| {
                state
                    .compute
                    .as_ref()
                    .map(|c| c.max_concurrent_tasks)
                    .filter(|&v| v > 0)
            })
            .unwrap_or(4);
        format!("CPU {max_cpu}% · RAM {max_ram}% · Max {max_tasks} threads")
    } else {
        "CPU 80% · RAM 85% · Max 4 threads".to_string()
    };

    let mut orch_strip = compact_surface_card(tokens, 10.0, 7.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Bolt, tokens.text_primary, 13.0))
                .child(label(
                    "Orchestration & Compute Caps",
                    12.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(spacer())
                .child(preset_picker)
                .child(button_with_kbd(
                    "providers-open-setup",
                    "Open setup",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::OpenSetup(SetupStep::Models),
                    hovered_test_id == Some("providers-open-setup"),
                    focused_test_id == Some("providers-open-setup"),
                    tokens,
                )),
        )
        .child(divider(tokens))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(label(
                    "Compute Caps",
                    12.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                ))
                .child(label(
                    cap_summary_text,
                    11.0,
                    FontWeight::Regular,
                    cap_summary_color,
                ))
                .child(spacer())
                .child(setting_switch(
                    "setting-toggle-compute-caps",
                    "Compute Caps",
                    state.compute_caps_enabled,
                    "compute_caps_enabled",
                    focused_test_id,
                    tokens,
                )),
        );

    if !is_demo && !state.workers.is_empty() {
        let worker_names: String = state
            .workers
            .iter()
            .take(4)
            .map(|w| {
                let sync_tag = if w.config_in_sync { "synced" } else { "drift" };
                format!("{} ({sync_tag})", w.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        orch_strip = orch_strip.child(divider(tokens)).child(
            Element::row(Role::Region)
                .with_test_id("providers-workers-row")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(label(
                    format!("Worker Nodes ({})", state.workers.len()),
                    12.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                ))
                .child(label(
                    worker_names,
                    11.0,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        );
    }

    base.child(header)
        .child(agy_card)
        .child(claude_card)
        .child(orch_strip)
}

#[allow(clippy::too_many_arguments)]
fn masked_credential_control(
    masked: &str,
    revealed_text: &str,
    revealed: bool,
    toggle_test_id: &str,
    toggle_label: &str,
    toggle_action: UiAction,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = hovered_test_id == Some(toggle_test_id);
    let focused = focused_test_id == Some(toggle_test_id);
    let display_text = if revealed { revealed_text } else { masked };
    let button_text = if revealed { "Hide" } else { "Show" };
    let fg = if hovered || revealed {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };

    let toggle_btn = Element::row(Role::Button)
        .with_test_id(toggle_test_id)
        .with_label(toggle_label)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(9.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else if revealed {
            tokens.bg_surface_active
        } else {
            tokens.bg_composer
        })
        .with_border(Border::new(
            if focused { 1.5 } else { 1.0 },
            if focused {
                tokens.focus_ring
            } else if revealed {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(6.0)
        .with_action(toggle_action)
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(revealed)
        .with_cursor(CursorKind::Pointer)
        .child(label(button_text, 11.5, FontWeight::Medium, fg));

    hstack(6.0)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(dark_input_box(display_text, true, Some(204.0), 28.0, tokens))
        .child(toggle_btn)
}

fn build_integrations_section(
    base: Element,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let header = section_header_with_action(
        "Integrations",
        "External tools available to agents via the Roger CLI and approval gate.",
        button_with_kbd(
            "integrations-refresh",
            "Refresh",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            None,
            None,
            UiAction::Custom("Refreshed integrations".to_string()),
            hovered_test_id == Some("integrations-refresh"),
            focused_test_id == Some("integrations-refresh"),
            tokens,
        ),
        tokens,
    );

    let is_demo = state.connection.is_demo();
    let linear_configured = is_demo
        || state
            .settings
            .as_ref()
            .is_some_and(|s| !s.linear_api_key.is_empty());
    let slack_configured = is_demo
        || state
            .settings
            .as_ref()
            .is_some_and(|s| !s.slack_bot_token.is_empty() || !s.slack_user_token.is_empty());

    let (linear_masked, linear_revealed) = if is_demo {
        ("••••••••••••••", "lin_api_demo_9f8e7d6c5b4a")
    } else if !linear_configured {
        ("Not configured", "Not configured")
    } else if state.read_only
        || state
            .settings
            .as_ref()
            .is_some_and(|s| s.linear_api_key == "[REDACTED]")
    {
        ("••••••••••••••", "Configured (redacted)")
    } else {
        ("••••••••••••••", "Configured (stored locally)")
    };

    let (slack_masked, slack_revealed) = if is_demo {
        ("••••••••••••••", "xoxp-demo-482190-fruitshop")
    } else if !slack_configured {
        ("Not configured", "Not configured")
    } else if state.read_only
        || state.settings.as_ref().is_some_and(|s| {
            s.slack_bot_token == "[REDACTED]" || s.slack_user_token == "[REDACTED]"
        })
    {
        ("••••••••••••••", "Configured (redacted)")
    } else {
        ("••••••••••••••", "Configured (stored locally)")
    };

    let credentials_card = surface_card(tokens, 6.0)
        .child(
            hstack(7.0)
                .child(Element::icon(IconKind::Lock, tokens.text_primary, 14.0))
                .child(label(
                    "API credentials",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )),
        )
        .child(paragraph(
            "Stored locally in Roger settings and never exposed to agent subprocesses. Environment variables LINEAR_API_KEY and SLACK_USER_TOKEN also work as fallbacks.",
            11.5,
            tokens.text_secondary,
            1.35,
        ))
        .child(setting_row(
            "Linear API key",
            "Lets agents search, comment on, and update issues (approval gated).",
            masked_credential_control(
                linear_masked,
                linear_revealed,
                state.reveal_linear_key,
                "integrations-toggle-linear-key",
                if state.reveal_linear_key {
                    "Hide Linear API key"
                } else {
                    "Show Linear API key"
                },
                UiAction::ToggleLinearKeyReveal,
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(divider(tokens))
        .child(setting_row(
            "Slack user token",
            "Lets agents read your channels and DMs, and post as you (approval gated).",
            masked_credential_control(
                slack_masked,
                slack_revealed,
                state.reveal_slack_token,
                "integrations-toggle-slack-token",
                if state.reveal_slack_token {
                    "Hide Slack user token"
                } else {
                    "Show Slack user token"
                },
                UiAction::ToggleSlackTokenReveal,
                hovered_test_id,
                focused_test_id,
                tokens,
            ),
            tokens,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .justify(Justify::End)
                        .shrink(0.0),
                )
                .child(button_with_kbd(
                    "integrations-save-credentials",
                    "Save credentials",
                    ButtonVariant::Primary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Saved API credentials".to_string()),
                    hovered_test_id == Some("integrations-save-credentials"),
                    focused_test_id == Some("integrations-save-credentials"),
                    tokens,
                )),
        );

    let status_row = |icon: IconKind, title: &str, desc: &str, right: Element| {
        let left = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
            .child(
                hstack(6.0)
                    .child(Element::icon(icon, tokens.text_primary, 13.0))
                    .child(label(title, 12.5, FontWeight::SemiBold, tokens.text_strong)),
            )
            .child(label(desc, 11.0, FontWeight::Regular, tokens.text_secondary));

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
            .child(right)
    };

    let status_section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(9.0).shrink(0.0))
        .child(
            vstack(2.0)
                .child(label(
                    "Integration status",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(label(
                    "Whether Linear, Slack, and the browser tool are ready to use.",
                    11.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        )
        .child(status_row(
            IconKind::Linear,
            "Linear",
            "Issue search, detail lookup, comments, and updates.",
            if linear_configured {
                check_status_pill("Configured", Tone::Success, tokens)
            } else {
                dot_status_pill("Not configured", Tone::Muted, tokens)
            },
        ))
        .child(divider(tokens))
        .child(status_row(
            IconKind::MessageSquare,
            "Slack",
            "Channels and DMs, history and threads, and posting.",
            if is_demo {
                check_status_pill("Connected as robin · Pixel Fruit", Tone::Success, tokens)
            } else if slack_configured {
                check_status_pill("Connected", Tone::Success, tokens)
            } else {
                dot_status_pill("Not configured", Tone::Muted, tokens)
            },
        ))
        .child(divider(tokens))
        .child(status_row(
            IconKind::Layers,
            "Browser (Playwright)",
            "Headless page capture and screenshot gallery.",
            hstack(8.0)
                .with_style(LayoutStyle::row().gap(8.0).align(Align::Center).shrink(0.0))
                .child(dot_status_pill("Fallback mode", Tone::Muted, tokens))
                .child(button_with_kbd(
                    "integrations-install-playwright",
                    "Install Playwright",
                    ButtonVariant::Secondary,
                    None,
                    None,
                    None,
                    UiAction::Custom("Installing Playwright".to_string()),
                    hovered_test_id == Some("integrations-install-playwright"),
                    focused_test_id == Some("integrations-install-playwright"),
                    tokens,
                )),
        ));

    base.child(header)
        .child(credentials_card)
        .child(status_section)
}
