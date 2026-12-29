use super::terminal_pane::{ink, machine_group, rail_row};
use crate::features::widgets::{icon_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ChatPane, ChatsAction, Color, CursorKind, Edges, FontWeight, IconKind, Role, UiAction,
};
use roger_kit::{divider, label, scroll_area, Tone};
use roger_layout::{AbsoluteInset, Align, Element, LayoutStyle};
use roger_protocol::OrchStandaloneChat;
use roger_state::features::chats::{ChatRow, ThreadBadge};
use roger_state::fields::standalone_tab;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

const PANEL_WIDTH: f32 = 220.0;
const STRIP_WIDTH: f32 = 56.0;
pub(super) const NARROW_VIEWPORT: f32 = 780.0;

pub(super) fn is_narrow(ctx: &RenderCtx<'_>) -> bool {
    ctx.viewport.width <= NARROW_VIEWPORT
}

pub(super) fn thread_pill(ctx: &RenderCtx<'_>, badge: ThreadBadge) -> Element {
    let tone = match badge {
        ThreadBadge::Building => Tone::Success,
        ThreadBadge::Running => Tone::Accent,
        ThreadBadge::Decision => Tone::Warning,
        ThreadBadge::Done => Tone::Muted,
    };
    let (bg, border, fg) = tone.colors(ctx.tokens);
    Element::row(Role::Badge)
        .with_label(badge.label())
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .h(16.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(roger_core::Border::new(1.0, border))
        .with_radius(999.0)
        .child(label(badge.label(), 9.5, FontWeight::Medium, fg))
}

fn toggle(ctx: &RenderCtx<'_>, pane: ChatPane, icons_only: bool) -> Element {
    let tokens = ctx.tokens;
    let segment = |test_id: &str, title: &str, icon: IconKind, target: ChatPane| {
        let selected = pane == target;
        let hovered = ctx.is_hovered(test_id);
        let mut row = Element::row(Role::Tab)
            .with_test_id(test_id)
            .with_label(title)
            .with_tooltip(title)
            .with_selected(selected)
            .with_action(ChatsAction::ShowPane(target).into())
            .with_focusable(true)
            .with_focused(ctx.is_focused(test_id))
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .h(26.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(roger_layout::Justify::Center),
            )
            .with_radius(6.0)
            .with_background(if selected {
                tokens.bg_selected
            } else if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .child(Element::icon(icon, ink(ctx, selected), 13.0));
        if !icons_only {
            row = row.child(label(title, 12.0, FontWeight::Medium, ink(ctx, selected)));
        }
        row
    };
    let style = if icons_only {
        LayoutStyle::column().w_full().gap(2.0).p(2.0)
    } else {
        LayoutStyle::row().w_full().gap(2.0).p(2.0)
    };
    Element::row(Role::TabList)
        .with_test_id("chat-pane-toggle")
        .with_label("Chat views")
        .with_style(style.shrink(0.0))
        .arrow_navigation(true)
        .with_background(tokens.bg_chat)
        .with_border(roger_core::Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(segment(
            "chat-pane-chat",
            "Chat",
            IconKind::MessageSquare,
            ChatPane::Chat,
        ))
        .child(segment(
            "chat-pane-terminal",
            "Terminal",
            IconKind::Terminal,
            ChatPane::Terminal,
        ))
}

fn section_header(ctx: &RenderCtx<'_>, title: &str, trailing: Option<Element>) -> Element {
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(24.0)
                .padding(Edges::new(0.0, 0.0, 0.0, 6.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().grow(1.0).shrink(1.0).min_w(0.0))
                .child(
                    label(
                        title,
                        ctx.tokens.size_2xs,
                        FontWeight::SemiBold,
                        ctx.tokens.text_muted,
                    )
                    .with_letter_spacing_em(0.03),
                ),
        );
    if let Some(trailing) = trailing {
        row = row.child(trailing);
    }
    row
}

fn chat_row(ctx: &RenderCtx<'_>, row: &ChatRow, selected: bool) -> Element {
    let tokens = ctx.tokens;
    let test_id = standalone_tab(&row.chat_id);
    let mut tab = rail_row(
        ctx,
        &test_id,
        &row.title,
        selected,
        28.0,
        UiAction::SelectStandaloneChat(row.chat_id.clone()),
    )
    .with_tooltip(row.title.clone());
    if row.replying {
        tab = tab.child(Element::icon(IconKind::Loader2, tokens.accent_text, 10.0));
    }
    tab = tab.child(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
            .child(
                label(
                    row.title.clone(),
                    11.5,
                    if selected {
                        FontWeight::SemiBold
                    } else {
                        FontWeight::Medium
                    },
                    ink(ctx, selected),
                )
                .ellipsis(),
            ),
    );
    if let Some(badge) = row.thread {
        tab = tab.with_value(badge.label()).child(thread_pill(ctx, badge));
    }
    tab
}

fn archived_row(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Element {
    let tokens = ctx.tokens;
    let title = strip_status_refs(&chat.title).into_owned();
    Element::row(Role::ListItem)
        .with_test_id(format!("standalone-archived-row-{}", chat.id))
        .with_label(title.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .padding(Edges::new(0.0, 0.0, 0.0, 6.0))
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(
                    label(title.clone(), 11.0, FontWeight::Regular, tokens.text_muted).ellipsis(),
                ),
        )
        .child(
            icon_button(
                ctx,
                &format!("standalone-restore-{}", chat.id),
                &format!("Restore {title}"),
                IconKind::RotateCcw,
                UiAction::RestoreStandaloneChat(chat.id.clone()),
            )
            .with_tooltip("Restore chat"),
        )
        .child(
            icon_button(
                ctx,
                &format!("standalone-delete-{}", chat.id),
                &format!("Delete {title}"),
                IconKind::Trash2,
                UiAction::DiscardStandaloneChat(chat.id.clone()),
            )
            .with_tooltip("Delete archived chat"),
        )
}

fn archived_section(ctx: &RenderCtx<'_>) -> Option<Element> {
    let archived = ctx.state.archived_standalone_chats();
    if archived.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let open = ctx.state.features.chats.archived_open;
    let hovered = ctx.is_hovered("standalone-archived");
    let head = Element::row(Role::Button)
        .with_test_id("standalone-archived")
        .with_label(format!("Archived chats ({})", archived.len()))
        .with_value(if open { "expanded" } else { "collapsed" })
        .with_action(ChatsAction::ToggleArchivedChats.into())
        .with_focusable(true)
        .with_focused(ctx.is_focused("standalone-archived"))
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .px(6.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .child(Element::icon(
            if open {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            tokens.text_muted,
            11.0,
        ))
        .child(label(
            format!("Archived ({})", archived.len()),
            11.0,
            FontWeight::Medium,
            tokens.text_muted,
        ));
    let mut section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .child(head);
    if open {
        section = section.children(archived.into_iter().map(|chat| archived_row(ctx, chat)));
    }
    Some(section)
}

fn chat_list(ctx: &RenderCtx<'_>) -> Element {
    let rows = ctx.state.side_chat_rows();
    let active = ctx
        .state
        .active_standalone_chat()
        .map(|chat| chat.id.as_str());
    let add = icon_button(
        ctx,
        "standalone-new-tab",
        "New chat",
        IconKind::Plus,
        ChatsAction::NewStandaloneTab.into(),
    );
    let mut list = scroll_area(ctx.ui, "chat-rail-list", ctx.tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .grow(1.0)
            .shrink(1.0)
            .min_h(0.0)
            .gap(2.0)
            .clip(),
    );
    if rows.is_empty() {
        list = list.child(
            Element::row(Role::Region)
                .with_test_id("chat-rail-empty")
                .with_style(LayoutStyle::row().px(6.0).py(8.0))
                .child(text_line(
                    "No chats yet",
                    ctx.tokens.size_xs,
                    ctx.tokens.text_muted,
                )),
        );
    }
    list = list.child(
        Element::column(Role::TabList)
            .with_label("Standalone chats")
            .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
            .arrow_navigation(true)
            .children(
                rows.iter()
                    .map(|row| chat_row(ctx, row, Some(row.chat_id.as_str()) == active)),
            ),
    );
    list = list.children(archived_section(ctx));
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .gap(4.0),
        )
        .child(section_header(ctx, "CHATS", Some(add)))
        .child(list)
}

fn terminal_list(ctx: &RenderCtx<'_>) -> Element {
    let selected = ctx
        .state
        .selected_terminal_card()
        .map(|card| card.id.as_str());
    scroll_area(ctx.ui, "terminal-rail", ctx.tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .gap(10.0)
                .clip(),
        )
        .children(
            ctx.state
                .terminal_machines()
                .iter()
                .map(|machine| machine_group(ctx, machine, selected)),
        )
}

fn full_panel(ctx: &RenderCtx<'_>, pane: ChatPane, with_toggle: bool) -> Element {
    let list = match pane {
        ChatPane::Chat => chat_list(ctx),
        ChatPane::Terminal => terminal_list(ctx),
    };
    Element::column(Role::Region)
        .with_test_id("chat-rail")
        .with_label("Chat sidebar")
        .with_style(
            LayoutStyle::column()
                .w(PANEL_WIDTH)
                .shrink(0.0)
                .min_h(0.0)
                .padding(Edges::xy(8.0, 10.0))
                .gap(10.0)
                .clip(),
        )
        .children(with_toggle.then(|| toggle(ctx, pane, false)))
        .children(with_toggle.then(|| divider(ctx.tokens)))
        .child(list)
}

fn strip(ctx: &RenderCtx<'_>, pane: ChatPane) -> Element {
    let open = ctx.state.features.chats.rail_open;
    let list_button = icon_button(
        ctx,
        "chat-rail-toggle",
        if open { "Hide list" } else { "Show list" },
        IconKind::MessagesSquare,
        ChatsAction::ToggleChatRail.into(),
    );
    Element::column(Role::Region)
        .with_test_id("chat-rail-strip")
        .with_label("Chat sidebar")
        .with_style(
            LayoutStyle::column()
                .w(STRIP_WIDTH)
                .shrink(0.0)
                .min_h(0.0)
                .padding(Edges::xy(8.0, 10.0))
                .gap(10.0)
                .align(Align::Center)
                .clip(),
        )
        .child(toggle(ctx, pane, true))
        .child(list_button)
}

pub(super) fn rail(ctx: &RenderCtx<'_>, pane: ChatPane) -> Element {
    if !is_narrow(ctx) {
        return full_panel(ctx, pane, true);
    }
    strip(ctx, pane)
}

pub(super) fn overlay(ctx: &RenderCtx<'_>, pane: ChatPane) -> Option<Element> {
    (is_narrow(ctx) && ctx.state.features.chats.rail_open).then(|| {
        full_panel(ctx, pane, false)
            .with_background(ctx.tokens.bg_elevated)
            .with_border(roger_core::Border::new(1.0, ctx.tokens.border_subtle))
            .with_style(
                LayoutStyle::column()
                    .w(PANEL_WIDTH)
                    .padding(Edges::xy(8.0, 10.0))
                    .gap(10.0)
                    .clip()
                    .pos_absolute(AbsoluteInset::new(
                        Some(0.0),
                        None,
                        Some(0.0),
                        Some(STRIP_WIDTH),
                    )),
            )
    })
}
