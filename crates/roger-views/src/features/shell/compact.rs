use crate::main_view::RenderCtx;
use roger_core::{
    Border, CompactTab, ComposerAction, CursorKind, Edges, FontKind, FontWeight, IconKind,
    PixelSpriteKind, Role, SettingsSection, SetupStep, ShellAction, TextAlign, TextStyle, UiAction,
};
use roger_kit::{label, spacer};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::ChatCommand;
use roger_state::logic::integrations::slack_threads::total_slack_unread;
use roger_state::ConnectionStatus;

pub(crate) const TAB_BAR_HEIGHT: f32 = 56.0;
pub(crate) const STRIP_HEIGHT: f32 = 44.0;
pub(crate) const TAP: f32 = 44.0;

pub(crate) fn tab_icon(tab: CompactTab) -> IconKind {
    match tab {
        CompactTab::Threads => IconKind::MessageSquare,
        CompactTab::Cards => IconKind::Layers,
        CompactTab::Orbit => IconKind::Orbit,
        CompactTab::Linear => IconKind::Linear,
        CompactTab::More => IconKind::Grid,
    }
}

pub(crate) fn fill_surface(mut surface: Element) -> Element {
    surface.style.inset = Some(AbsoluteInset::fill());
    surface.style.width = Dim::Auto;
    surface.style.height = Dim::Auto;
    surface.style.max_height = Dim::Auto;
    surface.style.margin = Edges::zero();
    surface
}

pub(crate) fn top_strip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let (text, color) = match &ctx.state.connection {
        ConnectionStatus::Connected | ConnectionStatus::Demo => ("Connected", tokens.success),
        ConnectionStatus::Connecting => ("Connecting", tokens.text_muted),
        ConnectionStatus::Reconnecting { .. } => ("Reconnecting", tokens.warning),
        _ => ("Offline", tokens.danger),
    };
    Element::row(Role::Region)
        .with_test_id("compact-top-strip")
        .with_label("Status")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(STRIP_HEIGHT)
                .px(14.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 20.0))
        .child(label("Roger", 14.0, FontWeight::Bold, tokens.text_strong))
        .child(spacer())
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                .with_radius(4.0)
                .with_background(color),
        )
        .child(label(text, 12.0, FontWeight::Medium, tokens.text_muted))
        .children((!ctx.state.features.shell.new_thread_open).then(|| new_thread_button(ctx)))
}

fn new_thread_button(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Button)
        .with_test_id("compact-new-thread")
        .with_label("New thread")
        .with_action(ShellAction::OpenNewThread.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(TAP)
                .h(TAP)
                .margin(Edges::new(0.0, -8.0, 0.0, 0.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(32.0)
                        .h(32.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .with_radius(16.0)
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Plus, tokens.text_on_accent, 18.0)),
        )
}

fn tab_button(ctx: &RenderCtx<'_>, tab: CompactTab, badge: usize) -> Element {
    let tokens = ctx.tokens;
    let active = ctx.state.features.shell.compact_tab == tab;
    let ink = if active {
        tokens.accent_text
    } else {
        tokens.text_muted
    };
    let id = format!("compact-tab-{}", tab.slug());
    let mut icon_cell = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(2.0))
        .child(Element::icon(tab_icon(tab), ink, 20.0));
    if badge > 0 {
        icon_cell = icon_cell.child(
            Element::row(Role::Region)
                .with_test_id("compact-tab-cards-badge")
                .with_style(
                    LayoutStyle::row()
                        .min_w(18.0)
                        .h(16.0)
                        .px(4.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .with_radius(8.0)
                .with_background(tokens.accent_color)
                .child(label(
                    badge.to_string(),
                    10.0,
                    FontWeight::Bold,
                    tokens.text_on_accent,
                )),
        );
    }
    let mut button = Element::column(Role::Tab)
        .with_test_id(id)
        .with_label(tab.title())
        .with_action(ShellAction::SetCompactTab(tab).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w(0.0)
                .min_h(TAP)
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(2.0),
        )
        .child(icon_cell)
        .child(label(tab.title(), 11.0, FontWeight::Medium, ink));
    button.selected = active;
    button
}

pub(crate) fn tab_bar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let badge = ctx.state.needs_attention_task_ids().len();
    let mut bar = Element::row(Role::TabList)
        .with_test_id("compact-tab-bar")
        .with_label("Sections")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(TAB_BAR_HEIGHT)
                .px(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_sidebar)
        .with_border(Border::new(1.0, tokens.border_subtle));
    for tab in CompactTab::ALL {
        bar = bar.child(tab_button(
            ctx,
            tab,
            if tab == CompactTab::Cards { badge } else { 0 },
        ));
    }
    bar
}

fn more_row(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    icon: IconKind,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(TAP + 8.0)
                .px(16.0)
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_lg)
        .child(Element::icon(icon, tokens.text_muted, 20.0))
        .child(
            Element::text(
                text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 15.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        )
        .child(Element::icon(
            IconKind::ChevronRight,
            tokens.text_muted,
            16.0,
        ))
}

fn slack_row(ctx: &RenderCtx<'_>) -> Element {
    let mut row = more_row(
        ctx,
        "compact-more-slack",
        "Slack",
        IconKind::MessageSquare,
        UiAction::ToggleSlackPanel,
    );
    let unread = total_slack_unread(&ctx.state.slack_threads);
    if unread > 0 {
        let chevron = row.children.len() - 1;
        row.children.insert(
            chevron,
            label(
                format!("{unread} new"),
                13.0,
                FontWeight::SemiBold,
                ctx.tokens.accent_text,
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
        row = row.with_label(format!("Slack, {unread} new"));
    }
    row
}

fn reset_row(ctx: &RenderCtx<'_>) -> Element {
    let resetting = ctx.state.is_loading(ChatCommand::ResetOrchestrator {});
    let row = more_row(
        ctx,
        "compact-more-reset",
        "Start a fresh Orchestrator session",
        IconKind::RotateCcw,
        ComposerAction::NewSession.into(),
    )
    .with_disabled(resetting);
    if resetting {
        row.with_effects(0.5, 0.0, 0.0)
    } else {
        row
    }
}

pub(crate) fn more_surface(ctx: &RenderCtx<'_>) -> Element {
    let mut list = Element::column(Role::Region)
        .with_test_id("compact-more")
        .with_label("More")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .p(16.0)
                .gap(10.0)
                .clip(),
        )
        .child(label(
            "More",
            20.0,
            FontWeight::Bold,
            ctx.tokens.text_strong,
        ));
    if ctx.state.slack_configured() {
        list = list.child(slack_row(ctx));
    }
    list.child(more_row(
        ctx,
        "compact-more-settings",
        "Settings",
        IconKind::Settings,
        UiAction::OpenSettings(SettingsSection::General),
    ))
    .child(more_row(
        ctx,
        "compact-more-models",
        "Models",
        IconKind::Cpu,
        UiAction::OpenSetup(SetupStep::Models),
    ))
    .child(reset_row(ctx))
}

pub(crate) fn surface(ctx: &RenderCtx<'_>, plain: bool) -> Vec<Element> {
    if ctx.state.features.shell.new_thread_open {
        return vec![super::new_thread::sheet(ctx)];
    }
    match ctx.state.features.shell.compact_tab {
        CompactTab::Threads => vec![crate::features::dock::dock(ctx)],
        CompactTab::Cards => vec![crate::features::cards::build_card_deck_stage(ctx)],
        CompactTab::Orbit => crate::features::orbit::build_orbit_stage(ctx, plain),
        CompactTab::Linear => crate::features::linear::elements(ctx)
            .into_iter()
            .take(1)
            .map(fill_surface)
            .collect(),
        CompactTab::More => {
            if ctx.state.slack_panel_open && ctx.state.slack_configured() {
                vec![fill_surface(crate::features::slack::panel(ctx))]
            } else {
                vec![more_surface(ctx)]
            }
        }
    }
}
