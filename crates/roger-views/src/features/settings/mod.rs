mod agents;
mod approvals;
mod devices;
mod general;
mod integrations;
mod mcp;
pub(crate) mod presets;
mod phone;
mod providers;
mod search;
mod shortcuts;
pub(crate) mod widgets;
mod transfer;
mod workers;
pub(crate) use transfer::confirm_modal as transfer_confirm_modal;
pub(crate) use workers::{
    busy_update_modal, is_busy, is_manual_only, manual_only_reason, threads_on,
};

pub(crate) use search::Search;

use crate::features::shell::{dialog_modal, DialogSpec};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, Edges, FontWeight, IconKind, Role, SettingsSection, Shadow, UiAction,
};
use roger_kit::{
    discard_bar, divider, guard_close, label, scroll_area, split_wrapping_row, text_field,
    ButtonVariant, FieldProps, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::WorkerAlertSeverity;
use widgets::{column, fill, row, wrapping_row, View};

const MODAL: &str = "settings-backdrop";
const SEARCH: &str = "settings-search";

pub fn build_settings_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let state = ctx.state;
    let close = if state.settings_submitting() {
        None
    } else {
        Some(guard_close(
            ctx.ui,
            MODAL,
            state.settings_dirty(),
            UiAction::CloseSettings,
        ))
    };
    dialog_modal(
        ctx,
        DialogSpec {
            id: MODAL,
            open: state.settings_open,
            dismiss: close.clone(),
            autofocus: None,
            top_anchored: false,
        },
        || card(ctx, close),
    )
}

fn card(ctx: &RenderCtx<'_>, close: Option<UiAction>) -> Element {
    let tokens = ctx.tokens;
    let view = View {
        ctx,
        state: ctx.state,
        tokens,
        search: Search::new(ctx.state),
    };
    let (width, height) = if ctx.is_compact() {
        (ctx.viewport.width, ctx.viewport.height)
    } else {
        (
            (ctx.viewport.width * 0.94).min(840.0),
            (ctx.viewport.height * 0.78)
                .min(660.0)
                .min(ctx.viewport.height - 140.0)
                + 55.0,
        )
    };

    let mut close_button =
        view.modal_close_button("settings-close", "Close settings", UiAction::CloseSettings);
    close_button.action = close;

    let header = row(12.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(14.0, 12.0, 12.0, 18.0))
                .align(Align::Start)
                .shrink(0.0),
        )
        .child(
            fill(0.0)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .margin(Edges::new(4.0, 0.0, 0.0, 0.0)),
                )
                .child(
                    label("Settings", 15.0, FontWeight::SemiBold, tokens.text_strong)
                        .with_role(Role::Heading),
                ),
        )
        .child(close_button);

    let compact = ctx.is_compact();
    let body = if compact {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().grow(1.0).min_h(0.0))
    } else {
        Element::row(Role::Region).with_style(LayoutStyle::row().w_full().grow(1.0).min_h(0.0))
    }
    .child(nav(&view))
    .child(
        Element::container(Role::Separator)
            .with_style(if compact {
                LayoutStyle::default().w_full().h(1.0).shrink(0.0)
            } else {
                LayoutStyle::default().w(1.0).h_full().shrink(0.0)
            })
            .with_background(tokens.border_subtle),
    )
    .child(
        Element::column(Role::Region)
            .with_test_id("settings-content")
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .w_full()
                    .min_w(0.0)
                    .min_h(0.0),
            )
            .child(content(&view)),
    );

    let mut card = Element::column(Role::Dialog)
        .with_test_id("settings-modal")
        .with_label("Settings")
        .with_style(LayoutStyle::column().w(width).h(height).clip())
        .with_background(tokens.bg_elevated)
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
        .children(discard_bar(ctx.ui, MODAL, UiAction::CloseSettings, tokens));
    if view.search.searching() {
        card = card.on_escape(roger_core::SettingsAction::FocusSetting(SEARCH.to_string()).into());
    }
    card
}

fn clear_search() -> UiAction {
    UiAction::InputChanged {
        id: SEARCH.to_string(),
        text: String::new(),
    }
}

fn nav(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let focused = view.ctx.ui.is_focused(SEARCH);
    let hovered = view.ctx.ui.is_hovered(SEARCH);
    let has_query = !view.state.settings_search_text.is_empty();
    let mut search = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .padding(Edges::new(0.0, 6.0, 0.0, 8.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(if focused {
            Border::new(2.0, tokens.focus_ring)
        } else if hovered {
            Border::new(1.0, tokens.border_medium)
        } else {
            Border::new(1.0, tokens.border_subtle)
        })
        .with_radius(tokens.radius_md)
        .child(Element::icon(IconKind::Search, tokens.text_muted, 14.0))
        .child(
            text_field(
                view.ctx.ui,
                SEARCH,
                FieldProps {
                    value: Some(&view.state.settings_search_text),
                    placeholder: "Search settings",
                    size: 13.0,
                    lines: 1..=1,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_label("Search settings"),
        );
    if has_query {
        let clear_id = "settings-search-clear";
        let clear_hovered = view.ctx.ui.is_hovered(clear_id);
        let mut clear_btn = Element::row(Role::Button)
            .with_test_id(clear_id)
            .with_label("Clear search")
            .with_tooltip("Clear search")
            .with_action(clear_search())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(4.0)
            .with_style(
                LayoutStyle::row()
                    .w(20.0)
                    .h(20.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                IconKind::X,
                if clear_hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
                14.0,
            ));
        if clear_hovered {
            clear_btn = clear_btn.with_background(tokens.bg_surface_hover);
        }
        search = search.child(clear_btn);
    }

    let compact = view.ctx.is_compact();
    let mut tabs = column(1.0)
        .with_role(Role::TabList)
        .with_test_id("settings-nav")
        .with_label("Settings sections")
        .arrow_navigation(false);
    for section in SettingsSection::ALL {
        tabs = tabs.child(tab(view, section));
    }

    if compact {
        tabs = tabs.with_style(LayoutStyle::row().w_full().gap(4.0).wrapping());
    }
    column(10.0)
        .with_style(if compact {
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(10.0, 10.0))
                .gap(8.0)
                .shrink(0.0)
        } else {
            LayoutStyle::column()
                .w(209.0)
                .h_full()
                .padding(Edges::xy(10.0, 14.0))
                .gap(10.0)
                .shrink(0.0)
        })
        .with_background(tokens.bg_surface)
        .child(search)
        .child(tabs)
}

fn tab(view: &View<'_>, section: SettingsSection) -> Element {
    let (tokens, state) = (view.tokens, view.state);
    let id = format!("settings-nav-{}", section.id());
    let searching = view.search.searching();
    let selected = !searching && state.settings_section == section;
    let count = view.search.count(section);
    let dimmed = searching && count == 0;
    let icon = match section {
        SettingsSection::General => IconKind::SlidersHorizontal,
        SettingsSection::Shortcuts => IconKind::Keyboard,
        SettingsSection::Approvals => IconKind::ShieldCheck,
        SettingsSection::Agents => IconKind::Bot,
        SettingsSection::McpServers => IconKind::Server,
        SettingsSection::Providers => IconKind::Cpu,
        SettingsSection::Workers => IconKind::Cloud,
        SettingsSection::Integrations => IconKind::Plug,
    };
    struct TabBadge {
        count: usize,
        what: &'static str,
        tone: Tone,
        test_id: Option<&'static str>,
        tooltip: Option<String>,
    }
    let badge = if searching {
        (count > 0).then_some(TabBadge {
            count,
            what: "matches",
            tone: Tone::Neutral,
            test_id: None,
            tooltip: None,
        })
    } else {
        match section {
            SettingsSection::Approvals => Some(state.saved_approval_rules().len())
                .filter(|&n| n > 0)
                .map(|n| TabBadge {
                    count: n,
                    what: "saved",
                    tone: Tone::Neutral,
                    test_id: None,
                    tooltip: None,
                }),
            SettingsSection::McpServers if !state.mcp_servers.is_empty() => Some(TabBadge {
                count: state.mcp_servers.iter().filter(|s| s.enabled).count(),
                what: "enabled",
                tone: Tone::Neutral,
                test_id: None,
                tooltip: None,
            }),
            SettingsSection::Workers => state.worker_mismatch_alert().map(|alert| {
                let tone = match alert.severity {
                    WorkerAlertSeverity::Danger => Tone::Danger,
                    WorkerAlertSeverity::Warning => Tone::Warning,
                };
                let what = if alert.count == 1 {
                    "version alert"
                } else {
                    "version alerts"
                };
                TabBadge {
                    count: alert.count,
                    what,
                    tone,
                    test_id: Some("settings-nav-workers-badge"),
                    tooltip: Some(alert.title),
                }
            }),
            _ => None,
        }
    };
    let hovered = view.ctx.ui.is_hovered(&id);
    let ink = if selected {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let name = match &badge {
        Some(b) => format!("{} {} {}", section.label(), b.count, b.what),
        None => section.label().to_string(),
    };
    let mut tab = row(8.0)
        .with_role(Role::Tab)
        .with_test_id(id.clone())
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .px(8.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_md)
        .with_action(UiAction::SelectSettingsSection(section))
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, ink, 14.0))
        .child(fill(0.0).child(label(section.label(), 13.0, FontWeight::Medium, ink)));
    if let Some(b) = badge {
        let mut badge_el = view.badge(b.count.to_string(), b.tone);
        if let Some(tid) = b.test_id {
            badge_el = badge_el.with_test_id(tid);
        }
        if let Some(tip) = b.tooltip {
            badge_el = badge_el.with_tooltip(tip);
        }
        tab = tab.child(badge_el);
    }
    if selected {
        tab = tab.with_background(tokens.bg_surface_active);
    } else if hovered {
        tab = tab.with_background(tokens.bg_surface_hover);
    }
    if dimmed {
        tab = tab.with_effects(0.55, 0.0, 0.0);
    }
    tab
}

struct Section {
    actions: Vec<Element>,
    blocks: Vec<Element>,
}

fn mac_only(view: &View<'_>, id: &str, text: &str) -> Element {
    view.empty_with_icon(id, Some(IconKind::Lock), text, None)
}

fn build(view: &View<'_>, section: SettingsSection) -> Section {
    if view.state.is_paired_device() {
        let text = match section {
            SettingsSection::McpServers => Some("MCP servers are managed on your Mac."),
            SettingsSection::Workers => Some("Workers and devices are managed on your Mac."),
            _ => None,
        };
        if let Some(text) = text {
            return Section {
                actions: Vec::new(),
                blocks: vec![mac_only(view, "settings-mac-only", text)],
            };
        }
    }
    match section {
        SettingsSection::General => general::build(view),
        SettingsSection::Shortcuts => shortcuts::build(view),
        SettingsSection::Approvals => approvals::build(view),
        SettingsSection::Agents => agents::build(view),
        SettingsSection::McpServers => mcp::build(view),
        SettingsSection::Providers => providers::build(view),
        SettingsSection::Workers => workers::build(view),
        SettingsSection::Integrations => integrations::build(view),
    }
}

fn section(view: &View<'_>, section: SettingsSection) -> Element {
    let tokens = view.tokens;
    let searching = view.search.searching();
    let Section { actions, blocks } = build(view, section);
    let id = section.id();

    let mut titles = column(3.0)
        .with_style(
            LayoutStyle::column()
                .gap(3.0)
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0),
        )
        .child(
            view.text_lh(
                section.label(),
                14.0,
                FontWeight::SemiBold,
                1.45,
                tokens.text_strong,
            )
            .with_role(Role::Heading),
        );
    if !searching {
        titles = titles.child(view.card_detail(search::description(section)));
    }
    let mut header = split_wrapping_row(12.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(12.0)
                .align(Align::Start)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(titles);
    if searching {
        header = header.child(wrapping_row(8.0).child(view.button_xs(
            &format!("settings-open-{id}"),
            &format!("Open {}", section.label()),
            ButtonVariant::Ghost,
            None,
            UiAction::SelectSettingsSection(section),
        )));
    } else if !actions.is_empty() {
        header = header.child(wrapping_row(8.0).children(actions));
    }
    let body = column(14.0)
        .with_style(LayoutStyle::column().w_full().gap(14.0).shrink(0.0))
        .children(blocks);
    column(12.0)
        .with_test_id(format!("settings-section-{id}"))
        .with_label(section.label())
        .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0))
        .child(header)
        .child(body)
}

fn content(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let searching = view.search.searching();
    let current = view.state.settings_section;
    let (id, name, role) = if searching {
        (
            "settings-scroll-search".to_string(),
            "Settings search results",
            Role::Region,
        )
    } else {
        (
            format!("settings-scroll-{}", current.id()),
            current.label(),
            Role::TabPanel,
        )
    };
    let mut content = scroll_area(view.ctx.ui, &id, tokens)
        .with_role(role)
        .with_label(name)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_w(0.0)
                .min_h(0.0)
                .padding(Edges::new(18.0, 22.0, 24.0, 22.0))
                .gap(26.0)
                .clip(),
        );
    if !searching {
        return content.child(section(view, current));
    }
    let count = view.search.matched.len();
    if count == 0 {
        let query = view.state.settings_search_text.trim();
        return content.child(view.empty_with_icon(
            "settings-no-match",
            Some(IconKind::Search),
            &format!("No settings match “{query}”."),
            None,
        ));
    }
    for found in SettingsSection::ALL {
        if view.search.count(found) > 0 {
            content = content.child(section(view, found));
        }
    }
    content
}

pub(crate) fn run(command: impl Into<roger_protocol::ApiCommand>) -> UiAction {
    UiAction::Run(Box::new(command.into()))
}
