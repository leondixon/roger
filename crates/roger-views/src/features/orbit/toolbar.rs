use super::is_quiet_light;
use crate::features::cards::build_card_strip;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CanvasMode, CanvasStyle, Color, CursorKind, Edges, FontWeight, IconKind,
    PixelSpriteKind, RobotFace, Role, UiAction, Wave,
};
use roger_kit::{label, spacer, wrapping_row};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};

const ORBIT_STYLE_POPOVER: &str = "orbit-style-menu";

pub(crate) fn build_orbit_style_popover(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let current = match ctx.state.canvas_style {
        CanvasStyle::Orbit25Light => CanvasStyle::Orbit25Light,
        _ => CanvasStyle::Orbit25,
    };
    roger_kit::popover(
        ctx.ui,
        ORBIT_STYLE_POPOVER,
        roger_layout::Placement {
            side: roger_layout::Side::Bottom,
            align: Align::End,
            offset: 6.0,
        },
        tokens,
        || {
            let styles = [
                (
                    "orbit-style-25d",
                    CanvasStyle::Orbit25,
                    "2.5D Orbit",
                    "Your repos as planets, with every thread",
                ),
                (
                    "orbit-style-light",
                    CanvasStyle::Orbit25Light,
                    "2.5D Light",
                    "Smaller and calmer, only what needs you",
                ),
            ];
            let mut menu = Element::column(Role::Menu)
                .with_label("Orbit style")
                .arrow_navigation(false)
                .with_style(LayoutStyle::column().min_w(248.0).p(4.0).gap(1.0));
            for (id, style, name, hint) in styles {
                let checked = current == style;
                let hovered = ctx.is_hovered(id) || ctx.is_focused(id);
                let mut item = Element::row(Role::MenuItem)
                    .with_test_id(id)
                    .with_label(name)
                    .with_checked(Some(checked))
                    .with_action(UiAction::SetCanvasStyle(style))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_radius(tokens.radius_sm)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::new(6.0, 8.0, 6.0, 4.0))
                            .gap(6.0)
                            .align(Align::Start)
                            .shrink(0.0),
                    )
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w(16.0)
                                    .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                                    .justify(Justify::Center)
                                    .shrink(0.0),
                            )
                            .child(Element::icon(
                                IconKind::Check,
                                if checked {
                                    tokens.accent_text
                                } else {
                                    Color::TRANSPARENT
                                },
                                12.0,
                            )),
                    )
                    .child(
                        Element::column(Role::Region)
                            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
                            .child(label(name, 11.0, FontWeight::SemiBold, tokens.text_primary))
                            .child(label(hint, 11.0, FontWeight::Regular, tokens.text_secondary)),
                    );
                if hovered {
                    item = item.with_background(tokens.bg_surface_hover);
                }
                menu = menu.child(item);
            }
            menu
        },
    )
}

pub(super) fn build_orbit_toolbar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_quiet_light = is_quiet_light(ctx);
    let repos_label = match ctx.state.repo_indexes.len() {
        1 => "Indexed · 1 repo".to_string(),
        count => format!("Indexed · {count} repos"),
    };

    let glass_bg = tokens.glass_pill_bg;
    let pill_bg = if is_quiet_light {
        Color::TRANSPARENT
    } else {
        glass_bg
    };
    let pill_border = if is_quiet_light {
        Color::TRANSPARENT
    } else {
        tokens.border_subtle
    };

    let plain = ctx.state.prefs.plain_view;
    let plain_hovered = ctx.is_hovered("orbit-plain-btn");
    let plain_fg = if plain {
        tokens.accent_text
    } else if plain_hovered {
        tokens.text_primary
    } else if is_quiet_light {
        tokens.text_muted
    } else {
        tokens.text_secondary
    };
    let mut plain_btn = Element::row(Role::Button)
        .with_test_id("orbit-plain-btn")
        .with_label("Plain")
        .with_action(roger_core::CanvasAction::SetPlainView(!plain).into())
        .with_selected(plain)
        .with_tooltip("Hide robots, background art, glows and idle animation")
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .child(Element::icon(IconKind::EyeOff, plain_fg, 11.0))
        .child(label("Plain", 11.0, FontWeight::Medium, plain_fg));
    if plain {
        plain_btn = plain_btn
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border));
    } else if plain_hovered {
        plain_btn = plain_btn
            .with_background(tokens.bg_surface_hover)
            .with_border(Border::new(1.0, tokens.border_medium));
    } else {
        if pill_bg.a > 0.0 {
            plain_btn = plain_btn.with_background(pill_bg);
        }
        if pill_border.a > 0.0 {
            plain_btn = plain_btn.with_border(Border::new(1.0, pill_border));
        }
    }

    let seg_orbit = Element::row(Role::Button)
        .with_test_id("orbit-mode-orbit")
        .with_label("Orbit")
        .with_tooltip("Roger and the crew, in the orbit style you picked")
        .with_selected(true)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_active)
        .with_radius(999.0)
        .with_action(UiAction::SetCanvasMode(CanvasMode::Orbit25))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Orbit, tokens.text_strong, 11.0))
        .child(label("Orbit", 11.0, FontWeight::SemiBold, tokens.text_strong));

    let mut segmented = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .p(2.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .child(seg_orbit);
    if pill_bg.a > 0.0 {
        segmented = segmented.with_background(pill_bg);
    }
    if pill_border.a > 0.0 {
        segmented = segmented.with_border(Border::new(1.0, pill_border));
    }

    let gear_open = ctx.ui.popovers.is_open(ORBIT_STYLE_POPOVER);
    let gear_hovered = ctx.is_hovered("orbit-settings") || gear_open;
    let mut gear_btn = Element::row(Role::Button)
        .with_test_id("orbit-settings")
        .with_label("Orbit style")
        .with_tooltip("Orbit style")
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_action(UiAction::Ui(roger_core::UiCommand::TogglePopover {
            id: ORBIT_STYLE_POPOVER.to_string(),
            anchor: roger_core::AnchorTo::Node("orbit-settings".to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Settings,
            if gear_hovered {
                tokens.text_primary
            } else if is_quiet_light {
                tokens.text_muted
            } else {
                tokens.text_secondary
            },
            13.0,
        ));
    if gear_hovered {
        gear_btn = gear_btn
            .with_background(tokens.bg_surface_hover)
            .with_border(Border::new(1.0, tokens.border_subtle));
    } else {
        if pill_bg.a > 0.0 {
            gear_btn = gear_btn.with_background(pill_bg);
        }
        if pill_border.a > 0.0 {
            gear_btn = gear_btn.with_border(Border::new(1.0, pill_border));
        }
    }

    let repos_active = ctx.state.repos_popover_open;
    let repos_hovered = ctx.is_hovered("orbit-repos-btn");
    let repos_loading = ctx.state.is_loading(roger_protocol::ProjectCommand::RepoIndexes {})
        || ctx.state.is_loading(roger_protocol::ProjectCommand::ReindexAll {});
    let repos_fg = if repos_active {
        tokens.accent_text
    } else if repos_hovered {
        tokens.text_primary
    } else if is_quiet_light {
        tokens.text_muted
    } else {
        tokens.text_secondary
    };
    let mut repos_pill = Element::row(Role::Button)
        .with_test_id("orbit-repos-btn")
        .with_label(repos_label.clone())
        .with_action(UiAction::ToggleReposPopover)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0)
                .min_w(0.0)
                .max_w_full(),
        )
        .with_radius(999.0)
        .child(Element::icon(
            if repos_loading {
                IconKind::Loader2
            } else {
                IconKind::Database
            },
            if repos_active || repos_hovered {
                repos_fg
            } else {
                tokens.text_muted
            },
            11.0,
        ))
        .child(label(repos_label, 11.0, FontWeight::Medium, repos_fg).ellipsis())
        .child(Element::icon(
            IconKind::ChevronDown,
            if repos_active || repos_hovered {
                repos_fg
            } else {
                tokens.text_muted
            },
            11.0,
        ));
    if repos_active {
        repos_pill = repos_pill
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border));
    } else if repos_hovered {
        repos_pill = repos_pill
            .with_background(tokens.bg_surface_hover)
            .with_border(Border::new(1.0, tokens.border_medium));
    } else {
        if pill_bg.a > 0.0 {
            repos_pill = repos_pill.with_background(pill_bg);
        }
        if pill_border.a > 0.0 {
            repos_pill = repos_pill.with_border(Border::new(1.0, pill_border));
        }
    }

    let right_group = wrapping_row(6.0)
        .child(plain_btn)
        .child(segmented)
        .child(gear_btn)
        .child(repos_pill);

    let (bar_top, bar_left) = if ctx.viewport.width <= 720.0 {
        (46.0, 16.0)
    } else {
        (12.0, 104.0)
    };
    let mut bar = Element::row(Role::Region)
        .with_test_id("orbit-toolbar")
        .with_label("Orbit toolbar")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::new(
                    Some(bar_top),
                    Some(16.0),
                    None,
                    Some(bar_left),
                ))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .gap(8.0),
        );

    if !is_quiet_light {
        let running = ctx
            .state
            .tasks
            .iter()
            .filter(|t| t.status == roger_protocol::OrchTaskStatus::Running)
            .count();
        let forging = ctx.state.is_roger_replying();
        let pill_surface = tokens.glass_pill_bg;
        let (pill_border, text_col) = if forging {
            (
                tokens.spark.with_alpha(0.42),
                tokens.text_primary,
            )
        } else if running > 0 {
            (tokens.border_medium, tokens.text_primary)
        } else {
            (tokens.border_subtle, tokens.text_secondary)
        };
        let mut status_pill = Element::row(Role::Region)
            .with_test_id("orbit-status-pill")
            .with_label("Orbit status")
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .px(10.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_background(pill_surface)
            .with_border(Border::new(1.0, pill_border))
            .with_radius(999.0);
        if forging {
            status_pill = status_pill
                .child(Element::pixel_art(
                    PixelSpriteKind::OrbitRoger {
                        face: RobotFace::Working,
                        tick: crate::features::dock::robot_tick(ctx),
                        centered: true,
                        reduced: ctx.ui.motion.reduced,
                    },
                    16.0,
                ))
                .child(
                    label("Roger dispatching…", 11.0, FontWeight::Medium, text_col).ellipsis(),
                );
        } else if running > 0 {
            status_pill = status_pill
                .child(ctx.pulsing(dot_el(tokens.success, 6.0), Wave::breathing(1.8)))
                .child(
                    label(
                        format!("{running} active · 2.5D Orbit"),
                        11.0,
                        FontWeight::Medium,
                        text_col,
                    )
                    .ellipsis(),
                );
        } else {
            status_pill = status_pill
                .child(Element::pixel_art(
                    PixelSpriteKind::OrbitRoger {
                        face: RobotFace::Idle,
                        tick: crate::features::dock::robot_tick(ctx),
                        centered: true,
                        reduced: ctx.ui.motion.reduced,
                    },
                    16.0,
                ))
                .child(
                    label(
                        "Roger standing by · 2.5D Orbit",
                        11.0,
                        FontWeight::Medium,
                        text_col,
                    )
                    .ellipsis(),
                );
        }
        bar = bar.child(status_pill);
    } else {
        bar = bar.child(spacer());
    }

    bar.child(right_group)
}

pub(super) fn build_orbit_card_strip(ctx: &RenderCtx<'_>) -> Option<Element> {
    let cards = ctx.deck_cards();
    if cards.is_empty() {
        return None;
    }
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let strip_top = if stage_w < 1480.0 { 54.0 } else { 12.0 };
    let (left_inset, right_inset) = if strip_top >= 54.0 {
        let layout =
            roger_state::logic::threads::threads_hud::compute_threads_dock_layout(stage_w);
        let dock_w = if crate::features::dock::is_expanded(ctx) {
            if ctx.state.threads_dock_view != roger_core::ThreadsDockView::Recent {
                layout.expanded_dock_width
            } else {
                layout.dock_width
            }
        } else {
            0.0
        };
        let slack_w = if crate::features::slack::is_open(ctx) {
            roger_state::logic::threads::threads_hud::SLACK_PANEL_WIDTH
        } else {
            0.0
        };
        let right_dock = dock_w.max(slack_w);
        let right = if right_dock > 0.0 {
            right_dock + 28.0
        } else {
            16.0
        };
        let left = 16.0_f32.max((stage_w - 640.0 - right).min(right));
        (left, right)
    } else {
        (16.0, 16.0)
    };
    let strip = build_card_strip(ctx, cards, is_quiet_light(ctx));
    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::new(
                        Some(strip_top),
                        Some(right_inset),
                        None,
                        Some(left_inset),
                    ))
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .child(strip),
    )
}

fn dot_el(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}
