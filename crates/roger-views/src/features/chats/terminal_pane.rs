use crate::features::cards::{machine_label, session_body, session_footer};
use crate::features::widgets::{empty_state, icon_button, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, ChatPane, ChatsAction, Color, CursorKind, Edges, FontWeight, IconKind, Role, UiAction,
};
use roger_kit::{
    divider, label, scroll_area, spacer, status_dot, text_field, ButtonVariant, FieldProps, Tone,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{TerminalCard, TerminalCardStatus};
use roger_state::features::chats::{TerminalMachine, TerminalSessionRow};
use roger_state::fields::terminal_title_field;

const RAIL_WIDTH: f32 = 188.0;

pub(super) fn rail(ctx: &RenderCtx<'_>, pane: ChatPane) -> Element {
    let tabs = Element::column(Role::TabList)
        .with_label("Chat views")
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .arrow_navigation(false)
        .child(pane_tab(
            ctx,
            "chat-pane-chat",
            "Chat",
            IconKind::MessageSquare,
            pane == ChatPane::Chat,
            ChatPane::Chat,
        ))
        .child(pane_tab(
            ctx,
            "chat-pane-terminal",
            "Terminal",
            IconKind::Terminal,
            pane == ChatPane::Terminal,
            ChatPane::Terminal,
        ));
    let mut rail = Element::column(Role::Region)
        .with_test_id("chat-rail")
        .with_label("Chat sidebar")
        .with_style(
            LayoutStyle::column()
                .w(RAIL_WIDTH)
                .shrink(0.0)
                .min_h(0.0)
                .padding(Edges::xy(8.0, 10.0))
                .gap(10.0)
                .clip(),
        )
        .child(tabs);
    if pane == ChatPane::Terminal {
        let selected = ctx
            .state
            .selected_terminal_card()
            .map(|card| card.id.as_str());
        let groups = scroll_area(ctx.ui, "terminal-rail", ctx.tokens)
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
            );
        rail = rail.child(divider(ctx.tokens)).child(groups);
    }
    rail
}

fn selection_bar(ctx: &RenderCtx<'_>, selected: bool) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(2.0).h(14.0).shrink(0.0))
        .with_background(if selected {
            ctx.tokens.accent_color
        } else {
            Color::TRANSPARENT
        })
        .with_radius(1.0)
}

fn rail_row(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    title: &str,
    selected: bool,
    height: f32,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let background = if selected {
        tokens.bg_selected
    } else if ctx.is_hovered(test_id) {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(title)
        .with_selected(selected)
        .with_action(action)
        .with_focusable(true)
        .with_focused(ctx.is_focused(test_id))
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(height)
                .px(6.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(background)
        .with_radius(6.0)
        .child(selection_bar(ctx, selected))
}

fn ink(ctx: &RenderCtx<'_>, selected: bool) -> Color {
    if selected {
        ctx.tokens.text_strong
    } else {
        ctx.tokens.text_secondary
    }
}

fn pane_tab(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    title: &str,
    icon: IconKind,
    selected: bool,
    pane: ChatPane,
) -> Element {
    rail_row(
        ctx,
        test_id,
        title,
        selected,
        28.0,
        ChatsAction::ShowPane(pane).into(),
    )
    .child(Element::icon(icon, ink(ctx, selected), 13.0))
    .child(label(title, 12.0, FontWeight::Medium, ink(ctx, selected)))
}

fn machine_status(ctx: &RenderCtx<'_>, machine: &TerminalMachine) -> (&'static str, Tone) {
    let reconnecting = machine.sessions.iter().any(|session| {
        ctx.state
            .terminal_card(&session.card_id)
            .is_some_and(|card| matches!(card.state, TerminalCardStatus::Reconnecting { .. }))
    });
    if reconnecting {
        ("Reconnecting", Tone::Warning)
    } else if machine.online {
        ("Online", Tone::Success)
    } else {
        ("Offline", Tone::Muted)
    }
}

fn machine_group(
    ctx: &RenderCtx<'_>,
    machine: &TerminalMachine,
    selected: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    let key = machine.target.key();
    let (status, tone) = machine_status(ctx, machine);
    let mut add = icon_button(
        ctx,
        &format!("terminal-new:{key}"),
        &format!("New terminal on {}", machine.name),
        IconKind::Plus,
        ChatsAction::NewTerminal(machine.target.clone()).into(),
    );
    if let Some(reason) = &machine.blocked {
        add = add
            .with_disabled(true)
            .with_effects(0.4, 0.0, 0.0)
            .with_tooltip(reason.clone());
    }
    let head = Element::row(Role::Region)
        .with_test_id(format!("terminal-machine:{key}"))
        .with_label(machine.name.clone())
        .with_value(status)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(0.0, 0.0, 0.0, 6.0))
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(status_dot(tone, 7.0, tokens).with_tooltip(status))
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(
                    label(
                        machine.name.clone(),
                        11.0,
                        FontWeight::SemiBold,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                ),
        )
        .child(add);
    let mut group = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .child(head);
    if !machine.sessions.is_empty() {
        group = group.child(
            Element::column(Role::TabList)
                .with_label(format!("Terminals on {}", machine.name))
                .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
                .arrow_navigation(false)
                .children(
                    machine
                        .sessions
                        .iter()
                        .map(|session| session_tab(ctx, session, selected)),
                ),
        );
    }
    if !machine.online {
        group = group.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::new(0.0, 0.0, 0.0, 20.0))
                        .shrink(0.0),
                )
                .child(label(
                    "Offline",
                    10.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }
    group
}

fn session_tab(
    ctx: &RenderCtx<'_>,
    session: &TerminalSessionRow,
    selected: Option<&str>,
) -> Element {
    let selected = selected == Some(session.card_id.as_str());
    let mut tab = rail_row(
        ctx,
        &format!("terminal-tab:{}", session.card_id),
        &session.title,
        selected,
        26.0,
        ChatsAction::SelectTerminal(session.card_id.clone()).into(),
    )
    .with_tooltip(session.title.clone())
    .child(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(0.0, 0.0, 0.0, 6.0))
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0),
            )
            .child(
                label(
                    session.title.clone(),
                    11.5,
                    FontWeight::Medium,
                    ink(ctx, selected),
                )
                .ellipsis(),
            ),
    );
    if session.from_thread {
        tab = tab.with_value("Asked for by a thread").child(label(
            "◆",
            9.0,
            FontWeight::Regular,
            ctx.tokens.accent_text,
        ));
    }
    tab
}

pub(super) fn terminal_pane(ctx: &RenderCtx<'_>) -> Element {
    let machines = ctx.state.terminal_machines();
    let pane = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .grow(1.0)
            .shrink(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .clip(),
    );
    let Some(card) = ctx.state.selected_terminal_card() else {
        return pane.child(no_session(ctx, &machines));
    };
    let pane = pane
        .child(session_head(ctx, card, &machines))
        .child(divider(ctx.tokens))
        .child(session_body(ctx, card));
    match session_footer(ctx, card) {
        Some(footer) => pane.child(divider(ctx.tokens)).child(footer),
        None => pane,
    }
}

fn no_session(ctx: &RenderCtx<'_>, machines: &[TerminalMachine]) -> Element {
    let title = if machines.iter().all(|machine| machine.sessions.is_empty()) {
        "No terminals open."
    } else {
        "Select a terminal."
    };
    let actions = machines
        .iter()
        .filter(|machine| machine.blocked.is_none())
        .map(|machine| {
            small_button(
                ctx,
                &format!("terminal-empty-new:{}", machine.target.key()),
                machine.name.clone(),
                ButtonVariant::Secondary,
                Some(IconKind::Plus),
                ChatsAction::NewTerminal(machine.target.clone()).into(),
            )
        })
        .collect();
    empty_state(ctx, "terminal-empty", title, "", actions)
}

fn session_head(ctx: &RenderCtx<'_>, card: &TerminalCard, machines: &[TerminalMachine]) -> Element {
    let tokens = ctx.tokens;
    let id = &card.id;
    let listed = machines.iter().find_map(|machine| {
        let session = machine
            .sessions
            .iter()
            .find(|session| session.card_id == *id)?;
        Some((session.title.as_str(), machine.name.as_str()))
    });
    let (title, machine) = listed.unwrap_or_else(|| {
        (
            card.title.as_deref().unwrap_or("Terminal"),
            machine_label(card),
        )
    });
    let head = Element::row(Role::Region)
        .with_test_id(format!("terminal-head:{id}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .shrink(0.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 22.0))
                .gap(6.0)
                .align(Align::Center),
        );
    let close = small_button(
        ctx,
        &format!("terminal-close:{id}"),
        "Close",
        ButtonVariant::Ghost,
        Some(IconKind::X),
        ChatsAction::CloseTerminal(id.clone()).into(),
    );
    if ctx.state.features.chats.renaming_terminal.as_deref() == Some(id.as_str()) {
        return head
            .child(rename_box(ctx, id))
            .child(small_button(
                ctx,
                &format!("terminal-rename-save:{id}"),
                "Save",
                ButtonVariant::Primary,
                None,
                ChatsAction::CommitTerminalRename.into(),
            ))
            .child(close);
    }
    head.child(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().shrink(1.0).min_w(0.0))
            .child(
                label(
                    format!("{title} · {machine}"),
                    12.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .ellipsis(),
            ),
    )
    .child(spacer())
    .child(small_button(
        ctx,
        &format!("terminal-rename:{id}"),
        "Rename",
        ButtonVariant::Ghost,
        Some(IconKind::Edit),
        ChatsAction::StartTerminalRename(id.clone()).into(),
    ))
    .child(close)
}

fn rename_box(ctx: &RenderCtx<'_>, card_id: &str) -> Element {
    let tokens = ctx.tokens;
    let field = terminal_title_field(card_id);
    let editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(ctx.state.field_text(&field)),
            placeholder: "Terminal name",
            size: tokens.size_sm,
            on_submit: Some(ChatsAction::CommitTerminalRename.into()),
            ..Default::default()
        },
        tokens,
    )
    .with_label("Terminal name");
    let border = if ctx.is_focused(&field) {
        tokens.accent_border
    } else {
        tokens.border_medium
    };
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .px(8.0)
                .py(4.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .on_escape(ChatsAction::CancelTerminalRename.into())
        .child(editor)
}
