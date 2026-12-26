use roger_core::{
    compute_orbit_scene, derive_dev_backend_update_display, Border, CanvasMode, CanvasStyle,
    CardsAction, Color, CursorKind, DevBackendUpdateDisplay, Edges, FontKind, FontWeight, IconKind,
    InspectorTab, PermissionTier, OrbitBotInput, OrbitPose, OrbitSceneParams, OrbitSign, PerfDisplayStyle,
    PixelSpriteKind, Rect, ResolvedTokens, Role, SettingsSection, SetupStep, Shadow, Size,
    TextAlign, TextInputTarget, TextStyle, ThemeMode, ThreadsDockView, ToastVariant, UiAction,
    UiCommand,
};
use roger_kit::{
    autonomy_toggle, badge, button_with_kbd, composer_spans, divider, flat_radio_option, hstack,
    kbd_chip, label, paragraph, rich::MarkdownView, send_button, spacer, text_field, tooltip_layer,
    ButtonVariant, FieldProps, Interaction, Tone,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayerSpec, LayoutStyle};
use roger_protocol::{
    OrchDecision, OrchTask, OrchTaskStatus, NO_REPO_PROJECT_ID,
};
use roger_state::logic::plan::plan_card::{plan_questions, PLAN_OTHER_OPTION_ID};
use roger_state::{AppState, ConnectionStatus, DeckCard, DeckCardKind, PlanStage};

pub struct RenderCtx<'a> {
    pub state: &'a AppState,
    pub tokens: &'a ResolvedTokens,
    pub viewport: Size,
    pub time_sec: f32,
    pub ui: &'a Interaction,
    pub focused_test_id: Option<&'a str>,
    pub hovered_test_id: Option<&'a str>,
    pub hot_reload_generation: u64,
}

impl<'a> RenderCtx<'a> {
    pub fn is_focused(&self, test_id: &str) -> bool {
        self.focused_test_id == Some(test_id)
    }

    pub fn is_hovered(&self, test_id: &str) -> bool {
        self.hovered_test_id == Some(test_id)
    }
}

pub fn build_main_view(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let mut root = Element::column(Role::Window)
        .with_test_id("roger-window")
        .with_label("Roger")
        .with_style(LayoutStyle::column().w_full().h_full().clip())
        .with_background(tokens.bg_sidebar)
        .child(build_titlebar(ctx))
        .child(build_workspace_frame(ctx));

    if ctx.state.inspector_task_id.is_some() {
        root = root.child(crate::inspector_view::build_inspector_view(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
            ctx.focused_test_id,
        ));
    }

    if ctx.state.setup_open {
        root = root.child(crate::setup_modal::build_setup_modal(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
            ctx.focused_test_id,
        ));
    }

    root = root.children(crate::settings_modal::build_settings_modal(ctx));
    root = root.children(crate::features::shell::lightbox(ctx));

    if let Some(toast) = ctx.state.status_toast.as_deref().filter(|s| !s.is_empty()) {
        let toast_layer = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::new(52.0, 0.0, 0.0, 0.0))
                    .align(Align::Start)
                    .justify(Justify::Center),
            )
            .with_layer(LayerSpec::overlay())
            .child(build_status_toast(
                toast,
                ctx.state.status_toast_variant,
                tokens,
            ));
        root = root.child(toast_layer);
    }

    root.children(tooltip_layer(ctx.ui, tokens))
}

fn build_titlebar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let mode_text = ctx.state.connection.mode_badge(ctx.state.read_only);
    let (badge_bg, badge_border, badge_fg, badge_dot) = match &ctx.state.connection {
        ConnectionStatus::Demo => (
            tokens.bg_surface,
            tokens.border_subtle,
            tokens.text_muted,
            tokens.text_muted,
        ),
        ConnectionStatus::Snapshot(_) => (
            tokens.accent_soft,
            tokens.accent_border,
            tokens.accent_text,
            tokens.accent_text,
        ),
        ConnectionStatus::Connected if ctx.state.read_only => (
            tokens.warning.with_alpha(0.14),
            tokens.warning.with_alpha(0.45),
            tokens.warning,
            tokens.warning,
        ),
        ConnectionStatus::Connected => (
            tokens.success.with_alpha(0.14),
            tokens.success.with_alpha(0.45),
            tokens.success,
            tokens.success,
        ),
        ConnectionStatus::Connecting | ConnectionStatus::Reconnecting { .. } => (
            tokens.warning.with_alpha(0.14),
            tokens.warning.with_alpha(0.45),
            tokens.warning,
            tokens.warning,
        ),
        ConnectionStatus::Offline(_) => (
            tokens.danger.with_alpha(0.14),
            tokens.danger.with_alpha(0.45),
            tokens.danger,
            tokens.danger,
        ),
    };

    let brand_icon = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(20.0)
                .h(20.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(5.0)
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 18.0));

    let brand = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(7.0).shrink(0.0))
        .child(brand_icon)
        .child(label("Roger", 13.5, FontWeight::Bold, tokens.text_strong));

    let mode_badge = Element::row(Role::Badge)
        .with_test_id("connection-mode-badge")
        .with_label(format!("Connection mode: {mode_text}"))
        .with_style(
            LayoutStyle::row()
                .h(20.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(badge_bg)
        .with_border(Border::new(1.0, badge_border))
        .with_radius(999.0)
        .child(dot_el(badge_dot, 5.5))
        .child(Element::text(
            mode_text,
            TextStyle {
                font: FontKind::Mono,
                size: 10.0,
                weight: FontWeight::SemiBold,
                line_height: 1.2,
                color: badge_fg,
                align: TextAlign::Center,
                wrap: false,
            },
        ));

    Element::row(Role::Region)
        .with_test_id("titlebar")
        .with_label("Titlebar")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 88.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(7.0)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(brand)
        .child(mode_badge)
}

fn is_quiet_light_orbit(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.canvas_mode == CanvasMode::Orbit25
        && ctx.state.canvas_style == CanvasStyle::Orbit25Light
}

fn is_dock_expanded(ctx: &RenderCtx<'_>) -> bool {
    if is_quiet_light_orbit(ctx) {
        !ctx.state.threads_dock_expanded || ctx.state.threads_dock_view != ThreadsDockView::Recent
    } else {
        ctx.state.threads_dock_expanded
    }
}

fn orbit_planet_count(state: &AppState) -> usize {
    if !state.connection.is_demo() || !state.projects.is_empty() {
        return state.planet_names().len().clamp(1, 5);
    }
    let mut unique_projects: Vec<&str> = Vec::new();
    for task in &state.tasks {
        if let Some(proj) = task.project_id.as_deref().filter(|s| !s.is_empty()) {
            if !unique_projects.contains(&proj) {
                unique_projects.push(proj);
            }
        }
    }
    if unique_projects.len() <= 1 && !state.tasks.is_empty() {
        1
    } else {
        5
    }
}

fn build_workspace_frame(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dock_expanded = is_dock_expanded(ctx);

    let top_glow = Element::radial_glow(
        0.5,
        -0.14,
        430.0,
        190.0,
        tokens.accent_color.with_alpha(0.08),
    )
    .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    let bottom_glow = Element::radial_glow(
        0.5,
        1.08,
        310.0,
        150.0,
        tokens.accent_color.with_alpha(0.05),
    )
    .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    let mut frame = Element::column(Role::Region)
        .with_test_id("orchestrator-stage")
        .with_label("Orchestrator stage")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .margin(Edges::new(0.0, 6.0, 6.0, 6.0))
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(top_glow)
        .child(bottom_glow);

    match ctx.state.canvas_mode {
        CanvasMode::Orbit25 => {
            let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
            let orbit_dark = tokens.theme == ThemeMode::Dark && !is_quiet_light;
            let stage_bounds = Rect::new(
                0.0,
                0.0,
                (ctx.viewport.width - 12.0).max(320.0),
                (ctx.viewport.height - 50.0).max(240.0),
            );
            let (orbit_params, bot_meta, planet_counts) =
                build_orbit_scene_data(ctx, false, is_quiet_light);
            let mut orbit_canvas = Element::orbit25_with_scene(
                ctx.time_sec,
                ctx.state.active_worker_count(),
                orbit_dark,
                tokens.accent_color,
                orbit_params.clone(),
            )
            .with_test_id("orbit-ambient")
            .with_label("Orbit 2.5D")
            .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
                Some(1.0),
                Some(1.0),
                Some(1.0),
                Some(1.0),
            )));
            if ctx.state.orbit_focused_planet.is_some() {
                orbit_canvas = orbit_canvas.with_action(UiAction::FocusOrbitPlanet(None));
            }
            frame = frame
                .child(orbit_canvas)
                .child(build_orbit_interactive_layer(
                    ctx,
                    stage_bounds,
                    &orbit_params,
                    &bot_meta,
                    &planet_counts,
                ))
                .child(build_orbit_toolbar(ctx))
                .child(build_orbit_card_strip(ctx));
        }
        CanvasMode::Cards => {
            if matches!(
                ctx.state.canvas_style,
                CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
            ) {
                let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
                let orbit_dark = tokens.theme == ThemeMode::Dark && !is_quiet_light;
                let (orbit_params, _, _) = build_orbit_scene_data(ctx, true, is_quiet_light);
                let orbit_canvas = Element::orbit25_with_scene(
                    ctx.time_sec,
                    ctx.state.active_worker_count(),
                    orbit_dark,
                    tokens.accent_color,
                    orbit_params,
                )
                .with_test_id("orbit-ambient")
                .with_label("Orbit 2.5D")
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                )));
                frame = frame.child(orbit_canvas);
            }
            frame = frame.child(build_card_deck_stage(ctx));
            if !dock_expanded {
                let hovered = ctx.is_hovered("cards-orbit-pill");
                let orbit_pill = Element::row(Role::Button)
                    .with_test_id("cards-orbit-pill")
                    .with_label("Orbit")
                    .with_action(UiAction::SetCanvasMode(CanvasMode::Orbit25))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::tr(14.0, 16.0))
                            .h(28.0)
                            .px(10.0)
                            .gap(5.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if hovered {
                        tokens.bg_surface_hover
                    } else {
                        tokens.bg_surface
                    })
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(999.0)
                    .child(Element::icon(IconKind::Orbit, tokens.text_secondary, 11.0))
                    .child(label("Orbit", 11.0, FontWeight::Medium, tokens.text_primary));
                frame = frame.child(orbit_pill);
            }
        }
    }

    if dock_expanded {
        frame = frame.child(build_threads_dock(ctx));
    } else {
        frame = frame.child(build_collapsed_dock_bar(ctx));
    }

    frame = frame
        .child(build_launcher_bar(ctx))
        .child(build_bottom_left_controls(ctx));

    if ctx.state.linear_pane_open {
        frame = frame.child(crate::overlays::build_linear_pane(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
        ));
        if ctx.state.linear_filter_menu_open {
            frame = frame.child(crate::overlays::build_linear_filter_menu(
                ctx.state,
                tokens,
                ctx.hovered_test_id,
            ));
        }
    } else {
        frame = frame.child(build_linear_pill(ctx));
    }

    if ctx.state.perf_popover_open {
        frame = frame.child(crate::overlays::build_perf_popover(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
        ));
    }

    if ctx.state.slack_panel_open {
        frame = frame.child(crate::overlays::build_slack_panel(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
        ));
    }

    if ctx.state.repo_popover_open {
        frame = frame.child(crate::overlays::build_repo_popover(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
        ));
    }

    if ctx.state.repos_popover_open {
        frame = frame.child(crate::overlays::build_indexed_repos_popover(
            ctx.state,
            tokens,
            ctx.hovered_test_id,
        ));
    }

    frame
}

fn build_orbit_toolbar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let active_workers = ctx.state.active_worker_count();
    let is_quiet_light = is_quiet_light_orbit(ctx);
    let repos_label = match ctx.state.projects.len() {
        0 => "No repos".to_string(),
        1 => "Indexed · 1 repo".to_string(),
        count => format!("Indexed · {count} repos"),
    };

    let pill_bg = if is_quiet_light {
        Color::TRANSPARENT
    } else {
        tokens.bg_surface
    };
    let pill_border = if is_quiet_light {
        Color::TRANSPARENT
    } else {
        tokens.border_subtle
    };

    let plain_hovered = ctx.is_hovered("orbit-plain-btn");
    let mut plain_btn = Element::row(Role::Button)
        .with_test_id("orbit-plain-btn")
        .with_label("Plain")
        .with_action(UiAction::SetCanvasStyle(CanvasStyle::Classic))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .child(Element::icon(IconKind::Layers, tokens.text_muted, 11.0))
        .child(label(
            "Plain",
            11.0,
            FontWeight::Medium,
            if plain_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if plain_hovered {
        plain_btn = plain_btn.with_background(tokens.bg_surface_hover);
    } else if pill_bg.a > 0.0 {
        plain_btn = plain_btn.with_background(pill_bg);
    }
    if pill_border.a > 0.0 {
        plain_btn = plain_btn.with_border(Border::new(1.0, pill_border));
    }

    let seg_board = Element::row(Role::Button)
        .with_test_id("orbit-mode-board")
        .with_label("Board")
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if ctx.is_hovered("orbit-mode-board") {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(6.0)
        .with_action(UiAction::SetCanvasMode(CanvasMode::Cards))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Grid, tokens.text_muted, 11.0))
        .child(label("Board", 11.0, FontWeight::Medium, tokens.text_muted));

    let graph_action = ctx
        .state
        .selected_task_id
        .clone()
        .or_else(|| ctx.state.tasks.first().map(|t| t.id.clone()))
        .map(|task_id| UiAction::OpenInspector {
            task_id,
            tab: InspectorTab::Impact,
        })
        .unwrap_or_else(|| UiAction::ShowToast("No active thread to inspect".to_string()));

    let seg_graph = Element::row(Role::Button)
        .with_test_id("orbit-mode-graph")
        .with_label("Graph")
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if ctx.is_hovered("orbit-mode-graph") {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(6.0)
        .with_action(graph_action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Share, tokens.text_muted, 11.0))
        .child(label("Graph", 11.0, FontWeight::Medium, tokens.text_muted));

    let mut seg_orbit = Element::row(Role::Button)
        .with_test_id("orbit-mode-orbit")
        .with_label("Orbit")
        .with_selected(true)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if is_quiet_light {
            Color::rgba(1.0, 1.0, 1.0, 0.82)
        } else {
            tokens.bg_surface_active
        })
        .with_radius(6.0)
        .with_action(UiAction::SetCanvasMode(CanvasMode::Orbit25))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Orbit, tokens.text_strong, 11.0))
        .child(label("Orbit", 11.0, FontWeight::SemiBold, tokens.text_strong));
    if is_quiet_light {
        seg_orbit = seg_orbit.with_border(Border::new(1.0, Color::rgba(0.0, 0.0, 0.0, 0.08)));
    }

    let mut segmented = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .p(2.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .child(seg_board)
        .child(seg_graph)
        .child(seg_orbit);
    if pill_bg.a > 0.0 {
        segmented = segmented.with_background(pill_bg);
    }
    if pill_border.a > 0.0 {
        segmented = segmented.with_border(Border::new(1.0, pill_border));
    }

    let gear_hovered = ctx.is_hovered("orbit-settings");
    let mut gear_btn = Element::row(Role::Button)
        .with_test_id("orbit-settings")
        .with_label("Orbit settings")
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .with_action(UiAction::OpenSettings(SettingsSection::General))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Settings, tokens.text_muted, 12.0));
    if gear_hovered {
        gear_btn = gear_btn.with_background(tokens.bg_surface_hover);
    } else if pill_bg.a > 0.0 {
        gear_btn = gear_btn.with_background(pill_bg);
    }
    if pill_border.a > 0.0 {
        gear_btn = gear_btn.with_border(Border::new(1.0, pill_border));
    }

    let repos_active = ctx.state.repos_popover_open;
    let repos_hovered = ctx.is_hovered("orbit-repos-btn");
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
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .child(Element::icon(IconKind::Database, tokens.text_muted, 11.0))
        .child(label(
            repos_label,
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
    if repos_active {
        repos_pill = repos_pill
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border));
    } else if repos_hovered {
        repos_pill = repos_pill.with_background(tokens.bg_surface_hover);
        if pill_border.a > 0.0 {
            repos_pill = repos_pill.with_border(Border::new(1.0, pill_border));
        }
    } else {
        if pill_bg.a > 0.0 {
            repos_pill = repos_pill.with_background(pill_bg);
        }
        if pill_border.a > 0.0 {
            repos_pill = repos_pill.with_border(Border::new(1.0, pill_border));
        }
    }

    let right_group = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
        .child(plain_btn)
        .child(segmented)
        .child(gear_btn)
        .child(repos_pill);

    let mut bar = Element::row(Role::Region)
        .with_test_id("orbit-toolbar")
        .with_label("Orbit toolbar")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::new(Some(12.0), Some(16.0), None, Some(16.0)))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0),
        );

    if !is_quiet_light {
        let status_pill = Element::row(Role::Region)
            .with_test_id("orbit-status-pill")
            .with_label("Orbit status")
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .px(10.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(999.0)
            .child(dot_el(tokens.success, 6.0))
            .child(label(
                format!("{active_workers} active · 2.5D Orbit"),
                11.0,
                FontWeight::Medium,
                tokens.text_secondary,
            ));
        bar = bar.child(status_pill);
    } else {
        bar = bar.child(spacer());
    }

    bar.child(right_group)
}

fn build_orbit_card_strip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_quiet_light = is_quiet_light_orbit(ctx);
    let cards = ctx.state.deck_cards();
    let hovered = ctx.is_hovered("orbit-card-strip");
    let strip_right = if is_dock_expanded(ctx) { 292.0 } else { 16.0 };

    let card_strip = if is_quiet_light {
        let count_text = if cards.is_empty() {
            "All caught up".to_string()
        } else {
            format!("{} need you", cards.len())
        };
        Element::row(Role::Button)
            .with_test_id("orbit-card-strip")
            .with_label(count_text.clone())
            .with_style(
                LayoutStyle::row()
                    .h(34.0)
                    .px(16.0)
                    .gap(7.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                Color::from_rgba8(0xf8, 0xf9, 0xfc, 0xff)
            } else {
                Color::WHITE
            })
            .with_border(Border::new(1.0, Color::rgba(0.0, 0.0, 0.0, 0.07)))
            .with_radius(999.0)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 6.0,
                blur: 18.0,
                spread: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.09),
            })
            .with_action(UiAction::SetCanvasMode(CanvasMode::Cards))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(dot_el(tokens.warning, 6.5))
            .child(label(
                count_text,
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
    } else {
        let mut strip = Element::row(Role::Button)
            .with_test_id("orbit-card-strip")
            .with_label("Return to cards")
            .with_style(
                LayoutStyle::row()
                    .h(38.0)
                    .px(18.0)
                    .gap(18.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(999.0)
            .with_action(UiAction::SetCanvasMode(CanvasMode::Cards))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer);

        if cards.is_empty() {
            strip = strip.child(label(
                "All caught up",
                12.0,
                FontWeight::Medium,
                tokens.text_secondary,
            ));
        } else {
            for card in &cards {
                let ticket = short_ticket_label(ctx.state, card);
                let item = Element::row(Role::Region)
                    .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
                    .child(dot_el(card_dot_color(card.kind, tokens), 6.0))
                    .child(label(
                        ticket,
                        12.0,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ));
                strip = strip.child(item);
            }
        }
        strip
    };

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::new(
                    Some(56.0),
                    Some(strip_right),
                    None,
                    Some(16.0),
                ))
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(card_strip)
}

struct OrbitBotMeta {
    task_id: String,
    title: String,
    bot_name: &'static str,
    status_label: &'static str,
}

const MAX_DEV_ERROR_CHARS: usize = 90;
const CREW_BOT_NAMES: [&str; 8] = [
    "Pip", "Milo", "Nova", "Chip", "Bramble", "Kiko", "Tally", "Sora",
];

fn build_orbit_scene_data(
    ctx: &RenderCtx<'_>,
    is_card_open: bool,
    is_quiet_light: bool,
) -> (OrbitSceneParams, Vec<OrbitBotMeta>, [usize; 5]) {
    let cards = ctx.state.deck_cards();
    let planet_count = orbit_planet_count(ctx.state);
    let hovered_planet = if is_card_open {
        None
    } else {
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-planet-"))
            .and_then(|s| s.parse::<usize>().ok())
    };
    let hovered_bot_task = if is_card_open {
        None
    } else {
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-bot-"))
    };

    let mut bots = Vec::with_capacity(ctx.state.tasks.len());
    let mut meta = Vec::with_capacity(ctx.state.tasks.len());
    let mut planet_counts = [0usize; 5];

    for (idx, task) in ctx.state.tasks.iter().enumerate() {
        let card = cards.iter().find(|c| c.task_id == task.id);
        let sign = card.and_then(|c| match c.kind {
            DeckCardKind::Plan => Some(OrbitSign::Plan),
            DeckCardKind::Decision => Some(OrbitSign::Decision),
            DeckCardKind::Permission => Some(OrbitSign::Permission),
            DeckCardKind::Review | DeckCardKind::Audit => Some(OrbitSign::Review),
            DeckCardKind::Blocked => None,
        });
        let pose = if task.status.is_active() {
            OrbitPose::Orbit
        } else if matches!(
            sign,
            Some(OrbitSign::Plan | OrbitSign::Decision | OrbitSign::Permission)
        ) {
            OrbitPose::Park
        } else {
            OrbitPose::Stand
        };
        let planet_idx = if planet_count == 1 {
            0
        } else {
            ctx.state
                .project_index_for_task(task)
                .min(planet_count.saturating_sub(1))
        };
        planet_counts[planet_idx] += 1;

        let hovered = hovered_bot_task == Some(task.id.as_str());
        let selected = !is_card_open
            && ctx.state.canvas_mode == CanvasMode::Cards
            && ctx.state.selected_task_id.as_deref() == Some(task.id.as_str());
        let status_label = if task.status.is_active() {
            "Building"
        } else if !task.blocked_by.is_empty() {
            "Blocked"
        } else {
            task.status.label()
        };

        bots.push(OrbitBotInput {
            bot_idx: (idx % 8) as u8,
            planet_idx,
            pose,
            sign,
            hovered,
            selected,
        });
        meta.push(OrbitBotMeta {
            task_id: task.id.clone(),
            title: task.title.clone(),
            bot_name: CREW_BOT_NAMES[idx % CREW_BOT_NAMES.len()],
            status_label,
        });
    }

    let side_inset = if is_dock_expanded(ctx) { 142.0 } else { 0.0 };
    let params = OrbitSceneParams {
        side_inset,
        focused_planet: if is_card_open {
            None
        } else {
            ctx.state.orbit_focused_planet
        },
        hovered_planet,
        bots,
        is_card_open,
        is_quiet_light,
        planet_count,
    };
    (params, meta, planet_counts)
}

fn build_orbit_interactive_layer(
    ctx: &RenderCtx<'_>,
    stage_bounds: Rect,
    params: &OrbitSceneParams,
    bot_meta: &[OrbitBotMeta],
    planet_counts: &[usize; 5],
) -> Element {
    let tokens = ctx.tokens;
    let scene = compute_orbit_scene(
        stage_bounds,
        ctx.time_sec,
        params,
    );

    let light_canvas = ctx.state.canvas_style == CanvasStyle::Orbit25Light
        || ctx.state.theme == ThemeMode::Light;
    let any_overlay_open = ctx.state.settings_open
        || ctx.state.setup_open
        || ctx.state.inspector_task_id.is_some()
        || ctx.state.repos_popover_open
        || ctx.state.repo_popover_open
        || ctx.state.action_in_repo_menu_open
        || ctx.state.audit_target_repo_menu_open
        || ctx.state.perf_popover_open
        || ctx.state.slack_panel_open
        || ctx.state.linear_pane_open;
    let stage_right = if is_dock_expanded(ctx) {
        (stage_bounds.width - 316.0).max(16.0)
    } else {
        stage_bounds.width
    };
    let visible_planets = if params.planet_count == 0 {
        5
    } else {
        params.planet_count.min(5)
    };

    let mut layer = Element::container(Role::Region)
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    let planet_names = ctx.state.planet_names();

    for (i, p) in scene.planets.iter().enumerate().take(visible_planets) {
        let hit_size = (p.radius_px * 2.0 + 10.0).max(36.0);
        let hx = (p.x - hit_size * 0.5).clamp(4.0, (stage_bounds.width - hit_size - 4.0).max(4.0));
        let hy = (p.y - hit_size * 0.5).clamp(4.0, (stage_bounds.height - hit_size - 4.0).max(4.0));
        let name = planet_names
            .get(i)
            .map(String::as_str)
            .unwrap_or("Workspace");
        let count = planet_counts[i];
        let thread_word = if count == 1 { "thread" } else { "threads" };
        let planet_tid = format!("orbit-planet-{i}");

        let planet_hit = Element::container(Role::Button)
            .with_test_id(planet_tid)
            .with_label(format!("{name}, {count} {thread_word}"))
            .with_selected(p.focused)
            .with_action(UiAction::FocusOrbitPlanet(Some(i)))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(hx, hy, hit_size, hit_size)));
        layer = layer.child(planet_hit);

        if p.dim < 0.5 {
            let label_w = 160.0;
            let lx = (p.x - label_w * 0.5).clamp(8.0, (stage_bounds.width - label_w - 8.0).max(8.0));
            let ly = (p.y + p.radius_px + 5.0).clamp(46.0, (stage_bounds.height - 68.0).max(46.0));
            let name_color = if light_canvas {
                if p.hovered || p.focused {
                    Color::from_rgba8(0x0d, 0x10, 0x17, 0xff)
                } else {
                    Color::from_rgba8(0x1f, 0x24, 0x30, 0xff)
                }
            } else if p.hovered || p.focused {
                Color::from_rgba8(0xf7, 0xf8, 0xf8, 0xff)
            } else {
                Color::from_rgba8(0xee, 0xf0, 0xf2, 0xff)
            };
            let count_color = if light_canvas {
                Color::from_rgba8(0x6b, 0x72, 0x80, 0xff)
            } else {
                Color::from_rgba8(0x9a, 0xa0, 0xa9, 0xff)
            };
            let pill = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .px(2.0)
                        .py(2.0)
                        .align(Align::Center)
                        .gap(5.0)
                        .shrink(0.0),
                )
                .child(label(name, 11.0, FontWeight::SemiBold, name_color))
                .child(Element::text(
                    format!("{count}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: count_color,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            let name_row = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .absolute(Rect::new(lx, ly, label_w, 22.0))
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(pill);
            layer = layer.child(name_row);
        }
    }

    let mut hovered_tooltip: Option<Element> = None;

    for b in &scene.bots {
        let Some(meta) = bot_meta.get(b.input_idx) else {
            continue;
        };
        let bot_tid = format!("orbit-bot-{}", meta.task_id);
        let hit = b.hit_size;
        let bx = (b.x - hit * 0.5).clamp(4.0, (stage_bounds.width - hit - 4.0).max(4.0));
        let by = (b.y - hit * 0.5).clamp(4.0, (stage_bounds.height - hit - 4.0).max(4.0));

        let bot_hit = Element::container(Role::Button)
            .with_test_id(bot_tid)
            .with_label(format!(
                "{}, {}, {}",
                meta.bot_name, meta.title, meta.status_label
            ))
            .with_selected(b.selected)
            .with_action(UiAction::OpenOrbitBot(meta.task_id.clone()))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(bx, by, hit, hit)));
        layer = layer.child(bot_hit);

        if b.hovered && !any_overlay_open {
            let tip_w = 280.0;
            let tip_h = 46.0;
            let max_tx = (stage_right - tip_w - 16.0).max(16.0);
            let tx = (b.x - tip_w * 0.5).clamp(16.0, max_tx);
            let ty = if b.y + hit * 0.5 + 10.0 + tip_h < stage_bounds.height - 76.0 {
                b.y + hit * 0.5 + 10.0
            } else {
                (b.y - hit * 0.5 - tip_h - 10.0).max(52.0)
            };
            let tip = Element::column(Role::Region)
                .with_test_id("orbit-bot-tooltip")
                .with_label(meta.title.clone())
                .with_style(
                    LayoutStyle::column()
                        .absolute(Rect::new(tx, ty, tip_w, tip_h))
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(2.0)
                        .justify(Justify::Center)
                        .clip(),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_radius(8.0)
                .with_shadow(Shadow {
                    offset_x: 0.0,
                    offset_y: 8.0,
                    blur: 20.0,
                    spread: 0.0,
                    color: tokens.shadow_pop,
                })
                .child(label(
                    truncate_chars(&meta.title, 46),
                    11.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(label(
                    format!("{} · {}", meta.bot_name, meta.status_label),
                    10.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ));
            hovered_tooltip = Some(tip);
        }
    }

    if let Some(tip) = hovered_tooltip {
        layer = layer.child(tip);
    }

    if ctx.state.orbit_focused_planet.is_some() {
        let hovered = ctx.is_hovered("orbit-whole-system");
        let whole_btn = Element::row(Role::Button)
            .with_test_id("orbit-whole-system")
            .with_label("Whole system")
            .with_action(UiAction::FocusOrbitPlanet(None))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::tl(50.0, 16.0))
                    .h(28.0)
                    .px(11.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(999.0)
            .child(Element::icon(IconKind::RotateCcw, tokens.text_secondary, 11.0))
            .child(label("Whole system", 11.0, FontWeight::Medium, tokens.text_primary));
        layer = layer.child(whole_btn);
    }

    layer
}

fn build_card_deck_stage(ctx: &RenderCtx<'_>) -> Element {
    let cards = ctx.state.deck_cards();
    let active_idx = if cards.is_empty() {
        0
    } else {
        ctx.state.selected_deck_index.min(cards.len() - 1)
    };
    let active_card = cards.get(active_idx);
    let canvas_w = (ctx.viewport.width - 12.0).max(320.0);
    let dock_open = is_dock_expanded(ctx);
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let right_dock_w = if dock_open {
        if elevated_dock || ctx.state.slack_panel_open {
            308.0
        } else {
            264.0
        }
    } else {
        0.0
    };
    let left_dock_w = if ctx.state.linear_pane_open { 264.0 } else { 0.0 };
    let dock_clearance = |w: f32| -> f32 {
        if w <= 0.0 {
            20.0
        } else {
            (w.ceil() + 32.0).max(20.0)
        }
    };
    let right_clear = dock_clearance(right_dock_w);
    let left_clear = dock_clearance(left_dock_w);
    let mirror = |side: f32, other: f32| -> f32 {
        side.max(other.min((canvas_w - 680.0 - other).floor()))
    };
    let right_inset = mirror(right_clear, left_clear);
    let left_inset = mirror(left_clear, right_inset);

    let mut deck_shell_style = LayoutStyle::column()
        .w_full()
        .max_w(820.0)
        .gap(10.0)
        .min_h(0.0);
    deck_shell_style.max_height = Dim::Percent(100.0);

    let deck_shell = Element::column(Role::Region)
        .with_style(deck_shell_style)
        .child(build_deck_nav(ctx, &cards, active_idx))
        .child(build_deck_card(ctx, active_card, active_idx, cards.len()));

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(Edges::new(12.0, right_inset, 114.0, left_inset))
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .child(deck_shell)
}

fn build_deck_tab_pill(
    test_id: &str,
    label_text: impl Into<String>,
    dot_color: Color,
    selected: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = label_text.into();
    let (bg, border, fg) = if selected {
        (
            tokens.bg_surface,
            Some(Border::new(1.0, tokens.border_subtle)),
            tokens.text_strong,
        )
    } else if hovered {
        (tokens.bg_surface_hover, None, tokens.text_primary)
    } else {
        (Color::TRANSPARENT, None, tokens.text_muted)
    };

    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(dot_el(dot_color, 6.0))
        .child(label(text, 11.5, FontWeight::Medium, fg));

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    if let Some(b) = border {
        el = el.with_border(b);
    }
    el
}

fn build_deck_nav(ctx: &RenderCtx<'_>, cards: &[DeckCard], active_idx: usize) -> Element {
    let tokens = ctx.tokens;
    let nav_bg = match tokens.theme {
        ThemeMode::Dark => Color::from_rgba8(16, 16, 18, 220),
        ThemeMode::Light => Color::from_rgba8(255, 255, 255, 220),
    };

    let mut pills = Element::row(Role::TabList)
        .with_label("Deck cards")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        );

    for (idx, card) in cards.iter().enumerate() {
        let test_id = format!("deck-tab-{idx}");
        let ticket = short_ticket_label(ctx.state, card);
        pills = pills.child(build_deck_tab_pill(
            &test_id,
            ticket,
            card_dot_color(card.kind, tokens),
            idx == active_idx,
            UiAction::SelectDeckIndex(idx),
            ctx.is_hovered(&test_id),
            tokens,
        ));
    }

    let mut header = Element::row(Role::Region)
        .with_test_id("deck-header")
        .with_label("Deck header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(6.0)
                .py(4.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(10.0)
                .shrink(0.0),
        )
        .with_background(nav_bg)
        .with_radius(8.0)
        .child(pills);

    if !cards.is_empty() {
        let counter = format!("{} of {}", active_idx + 1, cards.len());
        let counter_el = Element::text(
            counter,
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Right,
                wrap: false,
            },
        )
        .with_style(LayoutStyle::default().margin(Edges::new(0.0, 4.0, 0.0, 0.0)).shrink(0.0));

        let arrows = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
            .child(counter_el)
            .child(deck_arrow_button(
                "deck-prev",
                "Previous card",
                IconKind::ChevronLeft,
                UiAction::PrevDeckCard,
                ctx,
            ))
            .child(deck_arrow_button(
                "deck-next",
                "Next card",
                IconKind::ChevronRight,
                UiAction::NextDeckCard,
                ctx,
            ))
            .child(deck_arrow_button(
                "deck-put-away",
                "Put away cards",
                IconKind::X,
                UiAction::SetCanvasMode(CanvasMode::Orbit25),
                ctx,
            ));
        header = header.child(arrows);
    }

    header
}

fn deck_arrow_button(
    test_id: &str,
    accessible_label: &str,
    icon: IconKind,
    action: UiAction,
    ctx: &RenderCtx<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(accessible_label)
        .with_style(
            LayoutStyle::row()
                .w(24.0)
                .h(24.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            icon,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            13.0,
        ));

    if hovered {
        el = el.with_background(tokens.bg_surface_hover);
    }
    el
}

fn build_deck_card(
    ctx: &RenderCtx<'_>,
    active_card: Option<&DeckCard>,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let shadow = Shadow {
        offset_x: 0.0,
        offset_y: 2.0,
        blur: 14.0,
        spread: 0.0,
        color: Color::rgba(0.0, 0.0, 0.0, 0.22),
    };

    let Some(card) = active_card else {
        return build_empty_deck_card(ctx, shadow);
    };

    let base = Element::column(Role::Region)
        .with_test_id("active-deck-card")
        .with_label(card.title.clone())
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(shadow);

    match card.kind {
        DeckCardKind::Plan => build_plan_card(ctx, base, card, active_idx, total),
        DeckCardKind::Decision => build_decision_card(ctx, base, card, active_idx, total),
        DeckCardKind::Permission => build_permission_card(ctx, base, card, active_idx, total),
        DeckCardKind::Review => build_review_card(ctx, base, card, active_idx, total),
        DeckCardKind::Audit => build_audit_card(ctx, base, card, active_idx, total),
        DeckCardKind::Blocked => build_blocked_card(ctx, base, card, active_idx, total),
    }
}

fn source_thread_chips(ctx: &RenderCtx<'_>, task: Option<&OrchTask>, prefix: &str) -> Vec<Element> {
    let Some(t) = task else {
        return Vec::new();
    };
    let tokens = ctx.tokens;
    t.source_task_ids
        .iter()
        .map(|source_id| {
            let source_ref = ctx.state.format_source_thread_ref(source_id);
            let tid = format!("{prefix}-source-chip-{source_id}");
            let hovered = ctx.is_hovered(&tid);
            Element::row(Role::Button)
                .with_test_id(tid)
                .with_label(format!("From {source_ref}"))
                .with_action(UiAction::OpenInspector {
                    task_id: source_id.clone(),
                    tab: InspectorTab::Activity,
                })
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .px(6.0)
                        .py(1.5)
                        .align(Align::Center)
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
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(4.0)
                .child(Element::text(
                    format!("From {source_ref}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.2,
                        color: if hovered {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        },
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
        })
        .collect()
}

fn build_card_head(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let task = ctx.state.task_by_id(&card.task_id);
    let ticket = short_ticket_label(ctx.state, card);
    let dot_color = card_dot_color(card.kind, tokens);
    let model = task
        .map(|t| t.model.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let project = ctx
        .state
        .project_name_for(task.and_then(|t| t.project_id.as_deref()))
        .filter(|s| !s.is_empty());

    if card.kind == DeckCardKind::Permission {
        let mut left = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .min_w(0.0)
                    .align(Align::Center)
                    .gap(8.0)
                    .clip(),
            )
            .child(
                hstack(5.0)
                    .child(dot_el(dot_color, 6.0))
                    .child(label(card.kind.label(), 11.0, FontWeight::SemiBold, dot_color)),
            )
            .child(label(
                task.map(|t| t.title.as_str()).unwrap_or(card.title.as_str()),
                11.0,
                FontWeight::Medium,
                tokens.text_strong,
            ))
            .child(label(ticket, 11.0, FontWeight::Regular, tokens.text_muted));

        if let Some(proj) = project.as_deref() {
            left = left.child(label(proj, 11.0, FontWeight::Regular, tokens.text_muted));
        }
        left = left.child(label(model, 11.0, FontWeight::Regular, tokens.text_muted));

        let pos = Element::text(
            format!("{} / {}", active_idx + 1, total),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Right,
                wrap: false,
            },
        )
        .with_style(LayoutStyle::default().shrink(0.0));

        return Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 11.0))
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .gap(12.0)
                    .shrink(0.0),
            )
            .child(left)
            .child(pos);
    }

    let mut line1 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .clip(),
        )
        .child(
            hstack(5.0)
                .child(dot_el(dot_color, 6.0))
                .child(label(card.kind.label(), 11.0, FontWeight::SemiBold, dot_color)),
        )
        .child(label(
            ticket,
            11.0,
            FontWeight::SemiBold,
            tokens.accent_text,
        ));

    if card.kind == DeckCardKind::Review {
        let is_repoless = task.is_some_and(OrchTask::is_repoless);
        if !is_repoless {
            if let Some(branch) = task.and_then(|t| t.branch.as_deref()).filter(|s| !s.is_empty()) {
                line1 = line1.child(
                    hstack(4.0)
                        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                        .child(Element::text(
                            branch,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 11.0,
                                weight: FontWeight::Regular,
                                line_height: 1.3,
                                color: tokens.text_muted,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )),
                );
            } else {
                line1 = line1.child(label(
                    task.map(|t| t.title.as_str()).unwrap_or(card.title.as_str()),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_strong,
                ));
            }
        } else {
            line1 = line1.child(label(
                task.map(|t| t.title.as_str()).unwrap_or(card.title.as_str()),
                11.0,
                FontWeight::Medium,
                tokens.text_strong,
            ));
        }
    } else {
        line1 = line1.child(label(
            task.map(|t| t.title.as_str()).unwrap_or(card.title.as_str()),
            11.0,
            FontWeight::Medium,
            tokens.text_strong,
        ));
        if let Some(proj) = project.as_deref() {
            line1 = line1.child(label(proj, 11.0, FontWeight::Regular, tokens.text_muted));
        }
    }
    for chip in source_thread_chips(ctx, task, "card") {
        line1 = line1.child(chip);
    }

    let line2 = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0))
        .child(label(model, 11.0, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::Flag, tokens.text_muted, 10.0));

    let left = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
        .child(line1)
        .child(line2);

    let plan = card
        .decision_id
        .as_deref()
        .filter(|_| card.kind == DeckCardKind::Plan)
        .and_then(|id| ctx.state.decision_by_id(id));
    let pos_text = if let Some(plan) = plan {
        let steps = AppState::plan_step_count(plan);
        format!("Step {} / {steps}", ctx.state.plan_step.min(steps - 1) + 1)
    } else {
        format!("{} / {}", active_idx + 1, total)
    };
    let pos_color = if plan.is_some_and(|plan| ctx.state.plan_stage(plan) == PlanStage::Approve) {
        tokens.success
    } else {
        tokens.text_muted
    };

    let pos_el = Element::text(
        pos_text,
        TextStyle {
            font: FontKind::Mono,
            size: 11.0,
            weight: FontWeight::Regular,
            line_height: 1.3,
            color: pos_color,
            align: TextAlign::Right,
            wrap: false,
        },
    )
    .with_style(LayoutStyle::default().shrink(0.0));

    let card_auto = ctx.state.is_autonomous(&card.task_id);

    let right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(10.0).shrink(0.0))
        .child(autonomy_toggle(
            "card-autonomy-toggle",
            card_auto,
            UiAction::ToggleCardAutonomy(card.task_id.clone()),
            ctx.is_hovered("card-autonomy-toggle"),
            tokens,
        ))
        .child(pos_el);

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(right)
}

fn build_plan_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let stage = decision.map_or(PlanStage::Document, |d| ctx.state.plan_stage(d));
    let approve_step = decision.map_or(1, |d| AppState::plan_step_count(d) - 1);
    let plan_step = ctx.state.plan_step.min(approve_step);
    let decision_id = card
        .decision_id
        .clone()
        .unwrap_or_else(|| card.id.clone());

    let sep = || label("›", 11.0, FontWeight::Regular, tokens.border_medium);

    let mut stepper = Element::row(Role::TabList)
        .with_label("Plan steps")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 0.0))
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        )
        .child(plan_step_tab("plan-step-0", "Plan", 0, plan_step, ctx));
    for step in 1..approve_step {
        stepper = stepper.child(sep()).child(plan_step_tab(
            &format!("plan-step-{step}"),
            &format!("Decision {step}"),
            step,
            plan_step,
            ctx,
        ));
    }
    stepper = stepper.child(sep()).child(plan_step_tab(
        &format!("plan-step-{approve_step}"),
        "Approve",
        approve_step,
        plan_step,
        ctx,
    ));
    let asking = matches!(stage, PlanStage::Question { .. });
    if asking {
        stepper = stepper.child(spacer()).child(
            Element::row(Role::Button)
                .with_test_id("plan-step-discuss")
                .with_label("Discuss")
                .with_action(UiAction::ToggleDecisionDiscuss)
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .h(24.0)
                        .px(9.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if ctx.is_hovered("plan-step-discuss") {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(6.0)
                .child(Element::icon(IconKind::MessageSquare, tokens.text_secondary, 11.0))
                .child(label("Discuss", 11.0, FontWeight::Medium, tokens.text_secondary)),
        );
    }

    let body = match stage {
        PlanStage::Document => build_plan_step_doc(ctx, card),
        PlanStage::Question { .. } => build_plan_step_decision(ctx, card, decision),
        PlanStage::Approve => build_plan_step_approve(ctx, card, decision),
    };

    let note_src = if !ctx.state.card_note_text.is_empty() {
        ctx.state.card_note_text.as_str()
    } else {
        ctx.state.plan_note.as_str()
    };
    let note_has_text = !note_src.trim().is_empty();
    let note_focused = ctx.state.active_input == TextInputTarget::CardNote
        || ctx.is_focused("plan-note-input")
        || ctx.is_focused("plan-note-dock");
    let note_placeholder = match stage {
        PlanStage::Question { .. } => "Add a note or nuance for this decision... (optional)",
        PlanStage::Approve => "Add build guidance, or send changes to revise the plan...",
        PlanStage::Document => "Add a note or nuance for this plan... (optional)",
    };
    let note_input = build_inline_textbox(
        "plan-note-input",
        note_src,
        note_placeholder,
        note_focused,
        12.0,
        UiAction::FocusInput(TextInputTarget::CardNote),
        tokens,
    );
    let note_dock = Element::row(Role::Region)
        .with_test_id("plan-note-dock")
        .with_label("Plan note")
        .with_action(UiAction::FocusInput(TextInputTarget::CardNote))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(note_input)
        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 13.0))
        .child(send_button(
            "plan-note-send",
            note_has_text,
            false,
            26.0,
            UiAction::SubmitActiveInput,
            ctx.is_hovered("plan-note-send"),
            tokens,
        ));

    let artifact_count = ctx.state.artifacts_for_task(&card.task_id).len().max(1);
    let next_label = if plan_step + 1 == approve_step {
        "Review & Approve"
    } else if plan_step == 0 {
        "Start Decisions"
    } else {
        "Next Decision"
    };
    let primary_cta = match stage {
        PlanStage::Document | PlanStage::Question { .. } => button_with_kbd(
            "decision-next-step",
            next_label,
            ButtonVariant::Primary,
            None,
            Some(IconKind::ChevronRight),
            Some("⌘1"),
            UiAction::SetPlanStep(plan_step + 1),
            ctx.is_hovered("decision-next-step"),
            ctx.is_focused("decision-next-step"),
            tokens,
        ),
        PlanStage::Approve => button_with_kbd(
            "decision-approve",
            "Approve & Build",
            ButtonVariant::Primary,
            Some(IconKind::Check),
            None,
            Some("⌘1"),
            UiAction::ApproveDecision { decision_id },
            ctx.is_hovered("decision-approve"),
            ctx.is_focused("decision-approve"),
            tokens,
        ),
    };

    let mut footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "deck-dismiss",
            "Dismiss plan",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ));
    if plan_step > 0 {
        footer = footer.child(button_with_kbd(
            "plan-step-back",
            "Back",
            ButtonVariant::Ghost,
            Some(IconKind::ChevronLeft),
            None,
            None,
            UiAction::SetPlanStep(plan_step - 1),
            ctx.is_hovered("plan-step-back"),
            ctx.is_focused("plan-step-back"),
            tokens,
        ));
    }
    footer = footer
        .child(button_with_kbd(
            "plan-artifacts",
            format!("Artifacts ({artifact_count})"),
            ButtonVariant::Ghost,
            Some(IconKind::Layers),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Artifacts,
            },
            ctx.is_hovered("plan-artifacts"),
            ctx.is_focused("plan-artifacts"),
            tokens,
        ))
        .child(spacer())
        .child(primary_cta);

    base.child(build_card_head(ctx, card, active_idx, total))
        .child(divider(tokens))
        .child(stepper)
        .child(divider(tokens))
        .child(body)
        .child(divider(tokens))
        .child(note_dock)
        .child(divider(tokens))
        .child(footer)
}

fn plan_step_tab(
    test_id: &str,
    text: &str,
    step: usize,
    current_step: usize,
    ctx: &RenderCtx<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let active = current_step == step;
    let completed = current_step > step;
    let hovered = ctx.is_hovered(test_id);
    let fg = if active {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let weight = if active {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };

    let underline = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
        .with_background(if active {
            tokens.accent_color
        } else {
            Color::TRANSPARENT
        });

    let mut label_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0));
    if completed {
        label_row = label_row.child(Element::icon(IconKind::Check, tokens.success, 11.0));
    }
    label_row = label_row.child(label(text, 11.5, weight, fg));

    Element::column(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_selected(active)
        .with_action(UiAction::SetPlanStep(step))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::column()
                .padding(Edges::new(9.0, 2.0, 0.0, 2.0))
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label_row)
        .child(underline)
}

fn build_plan_step_doc(ctx: &RenderCtx<'_>, card: &DeckCard) -> Element {
    let tokens = ctx.tokens;
    let ticket = short_ticket_label(ctx.state, card);
    let ticket_title = if ticket == "FRUIT-5" {
        "Gift wrapping option".to_string()
    } else {
        ctx.state
            .task_by_id(&card.task_id)
            .map(|t| t.title.clone())
            .unwrap_or_else(|| card.title.clone())
    };

    let title_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(spacer())
        .child(
            Element::row(Role::Button)
                .with_test_id("plan-edit-btn")
                .with_label("Edit Plan")
                .with_action(UiAction::OpenInspector {
                    task_id: card.task_id.clone(),
                    tab: InspectorTab::Artifacts,
                })
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .align(Align::Center)
                        .gap(4.0)
                        .px(4.0)
                        .py(2.0)
                        .shrink(0.0),
                )
                .with_radius(4.0)
                .with_background(if ctx.is_hovered("plan-edit-btn") {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .child(Element::icon(
                    IconKind::Edit,
                    if ctx.is_hovered("plan-edit-btn") {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                    11.0,
                ))
                .child(label(
                    "Edit Plan",
                    11.0,
                    FontWeight::Medium,
                    if ctx.is_hovered("plan-edit-btn") {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                )),
        )
        .child(
            Element::row(Role::Button)
                .with_test_id("plan-full-screen")
                .with_label("Full screen")
                .with_action(UiAction::OpenInspector {
                    task_id: card.task_id.clone(),
                    tab: InspectorTab::Artifacts,
                })
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .align(Align::Center)
                        .gap(4.0)
                        .px(4.0)
                        .py(2.0)
                        .shrink(0.0),
                )
                .with_radius(4.0)
                .with_background(if ctx.is_hovered("plan-full-screen") {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .child(label(
                    "Full screen",
                    11.0,
                    FontWeight::Medium,
                    if ctx.is_hovered("plan-full-screen") {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(Element::icon(
                    IconKind::ArrowUpRight,
                    if ctx.is_hovered("plan-full-screen") {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                    12.0,
                )),
        );

    let backlog_pill = Element::row(Role::Badge)
        .with_label("Backlog")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(Element::icon(IconKind::TicketBacklog, tokens.text_muted, 12.0))
        .child(label("Backlog", 10.5, FontWeight::Regular, tokens.text_muted));

    let ticket_top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(7.0))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0))
        .child(label(ticket, 11.0, FontWeight::SemiBold, tokens.accent_text))
        .child(backlog_pill)
        .child(label(
            ticket_title,
            12.0,
            FontWeight::Medium,
            tokens.text_primary,
        ))
        .child(spacer())
        .child(Element::icon(IconKind::ExternalLink, tokens.text_muted, 11.0));

    let ticket_desc = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().padding(Edges::new(0.0, 0.0, 0.0, 18.0)))
        .child(paragraph(
            &card.summary,
            12.0,
            tokens.text_secondary,
            1.45,
        ));

    let subtle_tint = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.02),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.025),
    };
    let linear_box = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 9.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(subtle_tint)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(ticket_top)
        .child(ticket_desc);

    let spec_content = card
        .decision_id
        .as_deref()
        .and_then(|dec_id| {
            ctx.state
                .artifacts_for_decision(dec_id)
                .into_iter()
                .find(|a| a.kind == "spec" && a.content.is_some())
                .and_then(|a| a.content.as_deref())
        })
        .or_else(|| {
            ctx.state
                .artifacts_for_task(&card.task_id)
                .into_iter()
                .find(|a| a.kind == "spec" && a.content.is_some())
                .and_then(|a| a.content.as_deref())
        });

    let mut body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(title_row)
        .child(linear_box);

    if card.task_id == "otask_fruit_5" {
        let active_underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(tokens.accent_color);
        let clear_underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(Color::TRANSPARENT);

        let sec_tab_basket = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label("Basket", 12.0, FontWeight::SemiBold, tokens.text_strong))
            .child(active_underline);

        let sec_tab_price = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
                    .child(label("Price", 12.0, FontWeight::Medium, tokens.text_muted))
                    .child(label("D1", 10.0, FontWeight::SemiBold, tokens.text_muted)),
            )
            .child(clear_underline.clone());

        let sec_tab_checks = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label("Checks", 12.0, FontWeight::Medium, tokens.text_muted))
            .child(clear_underline);

        let walkthrough_tabs = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .gap(16.0)
                    .shrink(0.0),
            )
            .child(sec_tab_basket)
            .child(sec_tab_price)
            .child(sec_tab_checks)
            .child(spacer())
            .child(label(
                "All sections",
                11.5,
                FontWeight::Medium,
                tokens.text_muted,
            ));

        let section_content = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(4.0, 0.0, 12.0, 0.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label("Basket", 14.0, FontWeight::SemiBold, tokens.text_strong))
            .child(paragraph(
                "A \"Wrap it as a gift\" tick box above the totals.",
                13.5,
                tokens.text_primary,
                1.45,
            ));

        let pagination_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(8.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .shrink(0.0),
            )
            .child(label(
                "← Previous",
                11.5,
                FontWeight::Medium,
                tokens.text_muted.with_alpha(0.45),
            ))
            .child(Element::text(
                "1 / 3",
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ))
            .child(label(
                "Next: Price →",
                11.5,
                FontWeight::Medium,
                tokens.text_secondary,
            ));

        body = body
            .child(paragraph(
                "A tick box in the basket, priced in the basket rules and tested there.",
                13.5,
                tokens.text_primary,
                1.45,
            ))
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().shrink(0.0))
                    .child(walkthrough_tabs)
                    .child(divider(tokens)),
            )
            .child(section_content)
            .child(divider(tokens))
            .child(pagination_row);
    } else if let Some(md) = spec_content {
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
                .child(MarkdownView::new("plan-spec").view(md, tokens)),
        );
    }

    body
}

fn inline_code_pill(code: &str, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(Element::text(
            code,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

fn build_plan_step_decision(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
) -> Element {
    let tokens = ctx.tokens;
    let mut container = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip());

    if let Some(dec) = decision {
        let questions = plan_questions(dec);
        let total_questions = questions.len();
        let (index, question) = match ctx.state.plan_stage(dec) {
            PlanStage::Question { index, question } => (index, Some(question)),
            PlanStage::Document | PlanStage::Approve => (0, None),
        };
        let question_text = question.map_or(card.subtitle.as_str(), |q| q.prompt.as_str());
        let section_heading = question
            .and_then(|q| q.section_heading.as_deref())
            .filter(|heading| !heading.is_empty());

        let header = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(20.0, 22.0, 14.0, 22.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                format!("Decision {} of {total_questions}", index + 1),
                11.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ))
            .child(
                Element::text(
                    question_text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 17.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.32,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                )
                .with_role(Role::Heading),
            );

        let view_in_plan_hovered = ctx.is_hovered("plan-view-in-plan");
        let view_in_plan_fg = if view_in_plan_hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let mut view_in_plan_btn = Element::row(Role::Button)
            .with_test_id("plan-view-in-plan")
            .with_label("View in Plan")
            .with_action(UiAction::SetPlanStep(0))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(4.0, 2.0))
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0)
            .child(label("View in Plan", 11.0, FontWeight::Medium, view_in_plan_fg))
            .child(Element::icon(IconKind::ArrowUpRight, view_in_plan_fg, 11.0));
        if view_in_plan_hovered {
            view_in_plan_btn = view_in_plan_btn.with_background(tokens.bg_surface_hover);
        }

        let anchored_context = section_heading.map(|heading| {
        let anchored_top = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
            .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 13.0))
            .child(label(
                "Plan section",
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            ))
            .child(label(
                heading,
                11.0,
                FontWeight::Medium,
                tokens.text_primary,
            ))
            .child(spacer())
            .child(view_in_plan_btn);

        let mut anchored_context = Element::column(Role::Region)
            .with_test_id("plan-anchored-context")
            .with_label(format!("Plan section {heading}"))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 8.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .child(anchored_top);
        if ctx.state.connection.is_demo() {
            let anchored_body = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::new(0.0, 0.0, 0.0, 18.0))
                        .gap(5.0)
                        .align(Align::Center),
                )
                .child(inline_code_pill("totals", tokens))
                .child(label(
                    "in",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ))
                .child(inline_code_pill("src/cart.js", tokens))
                .child(label(
                    "adds the fee after any discount.",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ));
            anchored_context = anchored_context.child(anchored_body);
        }
        anchored_context
        });

        let list = decision_option_list(ctx, dec, "Plan decision options");

        container = container
            .child(header)
            .child(divider(tokens));
        if let Some(anchored_context) = anchored_context {
            container = container.child(anchored_context);
        }
        container = container.child(list);
    }

    container
}

fn build_plan_step_approve(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
) -> Element {
    let tokens = ctx.tokens;
    let reread_hovered = ctx.is_hovered("plan-reread");
    let reread_fg = if reread_hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut reread_btn = Element::row(Role::Button)
        .with_test_id("plan-reread")
        .with_label("Re-read Plan")
        .with_action(UiAction::SetPlanStep(0))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 2.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(4.0)
        .child(Element::icon(IconKind::FileText, reread_fg, 11.0))
        .child(label("Re-read Plan", 11.0, FontWeight::Medium, reread_fg));
    if reread_hovered {
        reread_btn = reread_btn.with_background(tokens.bg_surface_hover);
    }

    let top_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            match decision.map_or(0, |d| plan_questions(d).len()) {
                0 => "Ready to approve".to_string(),
                1 => "Ready to approve · 1 decision settled".to_string(),
                count => format!("Ready to approve · {count} decisions settled"),
            },
            11.0,
            FontWeight::SemiBold,
            tokens.success,
        ))
        .child(spacer())
        .child(reread_btn);

    let summary_text = decision
        .map(|d| d.summary.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();

    let settled_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(4.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            "Settled decisions",
            11.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(label(
            "Click any row to change",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let upper = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, 12.0, 22.0))
                .gap(12.0)
                .shrink(0.0),
        )
        .child(top_row)
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(paragraph(summary_text, 13.0, tokens.text_primary, 1.45))
        .child(settled_header);

    let mut body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(0.0, 0.0, 14.0, 0.0))
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(upper);

    if let Some(dec) = decision {
        let answers = ctx.state.answers(&dec.id);
        let mut settled_list = Element::column(Role::List)
            .with_label("Settled decisions")
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens));
        for (index, question) in plan_questions(dec).into_iter().enumerate() {
            let answer = answers.get(&question.id);
            let option = answer.and_then(|a| question.options.iter().find(|o| o.id == a.option_id));
            let chosen = option
                .map(|option| option.label.as_str())
                .or_else(|| answer.map(|a| a.custom_text.trim()))
                .filter(|text| !text.is_empty())
                .unwrap_or("Not answered yet");
            let heading = question
                .section_heading
                .as_deref()
                .filter(|heading| !heading.is_empty())
                .map(|heading| format!("· {heading}"))
                .unwrap_or_default();
            let row_id = format!("plan-settled-row-{index}");
            let row_hovered = ctx.is_hovered(&row_id);
            let line1 = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
                .child(label(
                    format!("{}. {}", index + 1, question.prompt),
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(label(
                    heading,
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(spacer())
                .child(label(
                    "Edit",
                    11.0,
                    FontWeight::Medium,
                    if row_hovered {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                ));

            let mut settled_row = Element::column(Role::Button)
                .with_test_id(row_id)
                .with_label(format!("{}: {chosen}", question.prompt))
                .with_action(UiAction::SetPlanStep(index + 1))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(22.0, 11.0))
                        .gap(4.0)
                        .shrink(0.0),
                )
                .child(line1)
                .child(label(
                    chosen,
                    13.0,
                    FontWeight::Medium,
                    tokens.text_strong,
                ));
            if row_hovered {
                settled_row = settled_row.with_background(tokens.bg_surface_hover);
            }
            settled_list = settled_list.child(settled_row).child(divider(tokens));
        }
        body = body.child(settled_list);
    }

    body
}

fn build_decision_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let decision_id = card
        .decision_id
        .clone()
        .unwrap_or_else(|| card.id.clone());

    let asked = decision.and_then(|d| {
        let id = ctx.state.current_question_id(d);
        d.questions.iter().find(|question| question.id == id)
    });
    let question_text = asked
        .map(|question| question.prompt.as_str())
        .or_else(|| decision.map(|d| d.question.as_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or(card.subtitle.as_str());

    if ctx.state.decision_discuss_open {
        return base.child(crate::overlays::build_decision_discuss_pane(
            ctx.state,
            ctx.ui,
            question_text,
            tokens,
            ctx.hovered_test_id,
        ));
    }

    let discuss_btn = Element::row(Role::Button)
        .with_test_id("decision-discuss")
        .with_label("Discuss")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if ctx.is_hovered("decision-discuss") {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .with_action(UiAction::ToggleDecisionDiscuss)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::MessageSquare,
            tokens.text_secondary,
            11.0,
        ))
        .child(label(
            "Discuss",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ));

    let eyebrow_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            "Mid-flight decision",
            11.0,
            FontWeight::SemiBold,
            tokens.warning,
        ))
        .child(discuss_btn);

    let mut top_body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, 16.0, 22.0))
                .gap(10.0)
                .shrink(0.0),
        )
        .child(eyebrow_row)
        .child(
            Element::text(
                question_text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.32,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        );

    let summary_src = decision
        .map(|d| d.summary.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(card.summary.as_str());
    if !summary_src.trim().is_empty() {
        let summary = MarkdownView {
            size: 13.5,
            line_height: 1.45,
            ..MarkdownView::new("decision-summary")
        };
        top_body = top_body.child(summary.view(summary_src, tokens));
    }

    let radio_list = decision.map_or_else(
        || Element::column(Role::List).with_label("Decision options"),
        |dec| decision_option_list(ctx, dec, "Decision options").child(divider(tokens)),
    );

    let later_questions =
        decision.is_some_and(|d| ctx.state.plan_step + 1 < d.questions.len());
    let dec_note_has_text = !ctx.state.card_note_text.trim().is_empty();
    let dec_note_focused = ctx.state.active_input == TextInputTarget::CardNote
        || ctx.is_focused("decision-note-input");
    let dec_note_input = build_inline_textbox(
        "decision-note-input",
        &ctx.state.card_note_text,
        "Anything to add? (optional nuance, pasted image, or quote)",
        dec_note_focused,
        12.0,
        UiAction::FocusInput(TextInputTarget::CardNote),
        tokens,
    );
    let dec_note_dock = Element::row(Role::Region)
        .with_test_id("decision-note-dock")
        .with_label("Decision note")
        .with_action(UiAction::FocusInput(TextInputTarget::CardNote))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 13.0))
        .child(dec_note_input)
        .child(send_button(
            "decision-note-send",
            dec_note_has_text,
            false,
            26.0,
            UiAction::SubmitActiveInput,
            ctx.is_hovered("decision-note-send"),
            tokens,
        ));

    let footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "deck-dismiss",
            "Dismiss",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ))
        .child(spacer())
        .child(button_with_kbd(
            "decision-approve",
            if later_questions { "Next question" } else { "Confirm choice" },
            ButtonVariant::Primary,
            None,
            None,
            Some("⌘1"),
            if later_questions {
                UiAction::SetPlanStep(ctx.state.plan_step + 1)
            } else {
                UiAction::ApproveDecision { decision_id }
            },
            ctx.is_hovered("decision-approve"),
            ctx.is_focused("decision-approve"),
            tokens,
        ));

    base.child(build_card_head(ctx, card, active_idx, total))
        .child(divider(tokens))
        .child(top_body)
        .child(radio_list)
        .child(dec_note_dock)
        .child(divider(tokens))
        .child(footer)
}

fn build_permission_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let task = ctx.state.task_by_id(&card.task_id);
    let perm = ctx.state.permission_for_task(&card.task_id);

    let agent_name = perm
        .map(|p| p.agent_id.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| task.map(|t| t.agent_id.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or("claude");

    let perm_kind = perm
        .map(|p| p.kind.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("execute");

    let command_title = perm
        .map(|p| p.title.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            card.summary
                .strip_prefix("Permission request:")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Run command")
                .replace('`', "")
        });

    let allow_once_label = perm
        .and_then(|p| {
            p.options
                .iter()
                .find(|o| o.kind.contains("allow_once"))
                .or_else(|| p.options.first())
                .map(|o| o.name.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Allow once");
    let allow_session_label = perm
        .and_then(|p| {
            p.options
                .iter()
                .find(|o| o.kind.contains("session"))
                .map(|o| o.name.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Allow for this session");
    let always_label = perm
        .and_then(|p| {
            p.options
                .iter()
                .find(|o| o.kind.contains("allow_always") || o.kind.contains("always"))
                .map(|o| o.name.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Always allow");
    let deny_label = perm
        .and_then(|p| {
            p.options
                .iter()
                .find(|o| o.kind.contains("reject") || o.kind.contains("deny"))
                .map(|o| o.name.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Deny");

    let footnote =
        "Inside a thread, Roger asks every time. Each choice here allows it once.".to_string();

    let request_id = perm.map(|p| p.id.clone()).unwrap_or_default();
    let answer = |tier| {
        UiAction::from(CardsAction::AnswerPermission {
            permission_id: request_id.clone(),
            tier,
            option_id: None,
        })
    };

    let pills_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
        .child(badge(perm_kind, Tone::Muted, tokens))
        .child(badge(agent_name, Tone::Muted, tokens));

    let actions_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0)
                .clip(),
        )
        .child(button_with_kbd(
            "perm-allow-once",
            allow_once_label,
            ButtonVariant::Primary,
            Some(IconKind::Check),
            None,
            Some("↵"),
            answer(PermissionTier::Once),
            ctx.is_hovered("perm-allow-once"),
            ctx.is_focused("perm-allow-once"),
            tokens,
        ))
        .child(button_with_kbd(
            "perm-allow-session",
            allow_session_label,
            ButtonVariant::Ghost,
            Some(IconKind::Clock),
            None,
            None,
            answer(PermissionTier::Session),
            ctx.is_hovered("perm-allow-session"),
            ctx.is_focused("perm-allow-session"),
            tokens,
        ))
        .child(button_with_kbd(
            "perm-always",
            always_label,
            ButtonVariant::Ghost,
            Some(IconKind::Refresh),
            None,
            Some("session"),
            answer(PermissionTier::Always),
            ctx.is_hovered("perm-always"),
            ctx.is_focused("perm-always"),
            tokens,
        ))
        .child(button_with_kbd(
            "perm-deny",
            deny_label,
            ButtonVariant::Ghost,
            Some(IconKind::X),
            None,
            None,
            answer(PermissionTier::Deny),
            ctx.is_hovered("perm-deny"),
            ctx.is_focused("perm-deny"),
            tokens,
        ));

    let body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .shrink(0.0),
        )
        .child(pills_row)
        .child(
            Element::text(
                command_title,
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(actions_row)
        .child(paragraph(footnote, 11.5, tokens.text_muted, 1.4));

    base.child(build_card_head(ctx, card, active_idx, total))
        .child(divider(tokens))
        .child(body)
}

fn build_review_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let is_demo = ctx.state.connection.is_demo();
    let task = ctx.state.task_by_id(&card.task_id);
    let is_fruit_2 = is_demo && card.task_id == "otask_fruit_2";

    let fruit_1_merged = ctx
        .state
        .history_tasks
        .iter()
        .any(|t| t.id == "otask_fruit_1");

    let relation_info: Option<(String, String, String)> = if is_demo {
        if is_fruit_2 {
            if fruit_1_merged {
                Some((
                    "Unblocked by".to_string(),
                    "FRUIT-1".to_string(),
                    "Merged".to_string(),
                ))
            } else {
                Some((
                    "Blocked by".to_string(),
                    "FRUIT-1".to_string(),
                    "In review".to_string(),
                ))
            }
        } else {
            Some((
                "Blocks".to_string(),
                "FRUIT-2".to_string(),
                "In review".to_string(),
            ))
        }
    } else if let Some(blocker) = task.and_then(|t| t.blocked_by.first()) {
        let target = ctx.state.task_by_id(&blocker.task_id);
        let key = target
            .and_then(|t| t.work_key.clone().filter(|s| !s.is_empty()))
            .or_else(|| target.map(|t| format!("ROGER-{}", t.ticket_number)))
            .unwrap_or_else(|| {
                if !blocker.title.is_empty() {
                    blocker.title.clone()
                } else {
                    blocker.task_id.clone()
                }
            });
        let status = if blocker.resolved_at.is_some() {
            "Merged".to_string()
        } else {
            target
                .map(|t| t.status.label().to_string())
                .unwrap_or_else(|| "Blocked".to_string())
        };
        let verb = if blocker.resolved_at.is_some() {
            "Unblocked by"
        } else {
            "Blocked by"
        };
        Some((verb.to_string(), key, status))
    } else if let Some(parent_id) = task.and_then(|t| t.parent_task_id.as_deref()) {
        let target = ctx.state.task_by_id(parent_id);
        let key = target
            .and_then(|t| t.work_key.clone().filter(|s| !s.is_empty()))
            .or_else(|| target.map(|t| format!("ROGER-{}", t.ticket_number)))
            .unwrap_or_else(|| parent_id.to_string());
        let status = target
            .map(|t| t.status.label().to_string())
            .unwrap_or_else(|| "Parent".to_string());
        Some(("Subthread of".to_string(), key, status))
    } else {
        None
    };

    let (diff_stats, file_count): (Option<(String, String)>, String) = if is_demo {
        if is_fruit_2 {
            (Some(("+18".to_string(), "-0".to_string())), "2 files".to_string())
        } else {
            (Some(("+33".to_string(), "-7".to_string())), "2 files".to_string())
        }
    } else if let Some(diff) = ctx.state.task_diffs.get(&card.task_id) {
        if diff.available {
            let add: usize = diff.files.iter().map(|f| f.additions).sum();
            let del: usize = diff.files.iter().map(|f| f.deletions).sum();
            let fc = if diff.files.len() == 1 {
                "1 file".to_string()
            } else {
                format!("{} files", diff.files.len())
            };
            (Some((format!("+{add}"), format!("-{del}"))), fc)
        } else {
            (None, "Changed files".to_string())
        }
    } else {
        (None, "Diff loading…".to_string())
    };

    let relations_strip = relation_info.map(|(rel_verb, rel_key, rel_status)| {
        let relation_pill = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(7.0, 2.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(6.0)
            .child(Element::icon(IconKind::TicketInReview, tokens.accent_text, 12.0))
            .child(label(rel_key, 11.0, FontWeight::SemiBold, tokens.text_primary))
            .child(label(
                rel_status.clone(),
                10.5,
                FontWeight::Regular,
                if rel_status == "Merged" {
                    tokens.success
                } else {
                    tokens.text_muted
                },
            ));

        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 8.0))
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(rel_verb, 11.0, FontWeight::Regular, tokens.text_muted))
            .child(relation_pill)
    });

    let domain_pills: Option<Element> = if is_demo {
        Some(if is_fruit_2 {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
                .child(domain_pill("Root Config", "2", tokens.success, tokens))
        } else {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
                .child(domain_pill("Core Source", "1", tokens.spark, tokens))
                .child(domain_pill("Test Suite", "1", tokens.danger, tokens))
        })
    } else if let Some(repo_idx) = ctx
        .state
        .repo_index_for_project(task.and_then(|t| t.project_id.as_deref()))
        .filter(|r| !r.domains.is_empty())
    {
        let palette = [tokens.spark, tokens.accent_text, tokens.success, tokens.merged];
        let mut row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0));
        for (i, d) in repo_idx.domains.iter().take(4).enumerate() {
            let color = palette[i % palette.len()];
            let count_str = d.file_count.to_string();
            row = row.child(domain_pill(&d.label, &count_str, color, tokens));
        }
        Some(row)
    } else {
        None
    };

    let summary = task
        .map(|t| t.latest_summary.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(card.summary.as_str());

    let review_pill = |tid: &str,
                       text: &str,
                       icon: IconKind,
                       icon_size: f32,
                       trailing_arrow: bool,
                       extra: Option<(&str, &str)>,
                       action: UiAction| {
        let hovered = ctx.is_hovered(tid);
        let mut row = Element::row(Role::Button)
            .with_test_id(tid)
            .with_label(text)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .padding(Edges::xy(10.0, 0.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::rgba(1.0, 1.0, 1.0, 0.025)
            })
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(6.0)
            .child(Element::icon(icon, tokens.text_secondary, icon_size))
            .child(label(text, 11.5, FontWeight::Medium, tokens.text_primary));
        if let Some((add, del)) = extra {
            row = row
                .child(Element::text(
                    add,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.2,
                        color: tokens.success,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(Element::text(
                    del,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.2,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
        }
        if trailing_arrow {
            row = row.child(Element::icon(IconKind::ArrowUpRight, tokens.text_muted, 11.0));
        }
        row
    };

    let diff_extra = diff_stats
        .as_ref()
        .map(|(a, d)| (a.as_str(), d.as_str()));

    let action_pills = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0).shrink(0.0))
        .child(review_pill(
            "review-run-to-test",
            "Run to test",
            IconKind::Play,
            11.0,
            false,
            None,
            UiAction::RunToTest(card.task_id.clone()),
        ))
        .child(review_pill(
            "review-open-diff",
            "Diff",
            IconKind::GitCompare,
            12.0,
            true,
            diff_extra,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Diff,
            },
        ))
        .child(review_pill(
            "review-open-impact",
            "Impact",
            IconKind::Share,
            12.0,
            true,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Impact,
            },
        ))
        .child(review_pill(
            "review-open-guide",
            "Review guide",
            IconKind::ListChecks,
            12.0,
            true,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::ReviewGuide,
            },
        ));

    let mut body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        );

    if let Some(pills) = domain_pills {
        body = body.child(pills);
    }

    if !summary.is_empty() {
        let mut summary_col = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
        for raw_line in summary.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(bullet_text) = trimmed.strip_prefix("- ") {
                let bullet_dot = Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .w(4.0)
                            .h(4.0)
                            .margin(Edges::new(7.5, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .with_background(tokens.text_muted)
                    .with_radius(2.0);
                summary_col = summary_col.child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().align(Align::Start).gap(8.0))
                        .child(bullet_dot)
                        .child(paragraph(
                            clean_inline_markdown(bullet_text),
                            13.5,
                            tokens.text_primary,
                            1.5,
                        )),
                );
            } else {
                summary_col = summary_col.child(paragraph(
                    clean_inline_markdown(trimmed),
                    13.5,
                    tokens.text_primary,
                    1.5,
                ));
            }
        }
        body = body.child(summary_col);
    }

    body = body.child(action_pills);

    let review_note_has_text = !ctx.state.card_note_text.trim().is_empty();
    let review_note_focused = ctx.state.active_input == TextInputTarget::CardNote
        || ctx.is_focused("review-note-input");
    let review_note_input = build_inline_textbox(
        "review-note-input",
        &ctx.state.card_note_text,
        "Anything to add? Ask for tweaks, paste an image, or quote text above...",
        review_note_focused,
        11.5,
        UiAction::FocusInput(TextInputTarget::CardNote),
        tokens,
    );

    let project_label = ctx
        .state
        .project_name_for(task.and_then(|t| t.project_id.as_deref()))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if is_demo {
                Some("Pixel Fruit Shop".to_string())
            } else {
                None
            }
        });

    let mut meta_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
        .child(label("Ready to ship", 11.0, FontWeight::Medium, tokens.warning));
    if let Some(proj) = project_label {
        meta_row = meta_row
            .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
            .child(label(proj, 11.0, FontWeight::Regular, tokens.text_muted));
    }
    if let Some((add, del)) = &diff_stats {
        meta_row = meta_row
            .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
            .child(label(add, 11.0, FontWeight::Medium, tokens.success))
            .child(label(del, 11.0, FontWeight::Medium, tokens.danger));
    }
    meta_row = meta_row
        .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(label(file_count, 11.0, FontWeight::Regular, tokens.text_muted));

    let followup_dock = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
                .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 13.0))
                .child(review_note_input)
                .child(send_button(
                    "review-note-send",
                    review_note_has_text,
                    false,
                    24.0,
                    UiAction::SubmitActiveInput,
                    ctx.is_hovered("review-note-send"),
                    tokens,
                )),
        )
        .child(meta_row);

    let merge_id = format!("task-merge-{}", card.task_id);
    let footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "deck-dismiss",
            "Close",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ))
        .child(button_with_kbd(
            "review-activity",
            "Activity",
            ButtonVariant::Ghost,
            Some(IconKind::Activity),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Activity,
            },
            ctx.is_hovered("review-activity"),
            ctx.is_focused("review-activity"),
            tokens,
        ))
        .child(spacer())
        .child(button_with_kbd(
            &merge_id,
            "Merge to main",
            ButtonVariant::Primary,
            Some(IconKind::GitBranch),
            None,
            Some("⌘1"),
            UiAction::MergeTask(card.task_id.clone()),
            ctx.is_hovered(&merge_id),
            ctx.is_focused(&merge_id),
            tokens,
        ));

    let mut out = base
        .child(build_card_head(ctx, card, active_idx, total))
        .child(divider(tokens));
    if let Some(strip) = relations_strip {
        out = out.child(strip).child(divider(tokens));
    }
    out.child(body)
        .child(divider(tokens))
        .child(followup_dock)
        .child(divider(tokens))
        .child(footer)
}

fn build_audit_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let is_demo = ctx.state.connection.is_demo();
    let task = ctx.state.task_by_id(&card.task_id);
    let ticket = short_ticket_label(ctx.state, card);
    let model = task
        .map(|t| t.model.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let project_name = ctx
        .state
        .project_name_for(task.and_then(|t| t.project_id.as_deref()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "No repo".to_string());

    let mut head_left = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(8.0).grow(1.0).min_w(0.0))
        .child(
            hstack(5.0)
                .child(dot_el(tokens.warning, 6.0))
                .child(label("Audit", 11.0, FontWeight::SemiBold, tokens.warning)),
        )
        .child(label("Read-only", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(label(ticket, 11.0, FontWeight::Medium, tokens.text_muted))
        .child(label(project_name.clone(), 11.0, FontWeight::Regular, tokens.text_muted));
    for chip in source_thread_chips(ctx, task, "audit") {
        head_left = head_left.child(chip);
    }
    head_left = head_left
        .child(label(model, 11.0, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::Flag, tokens.text_muted, 10.0));

    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(head_left)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(10.0).shrink(0.0))
                .child(autonomy_toggle(
                    "card-autonomy-toggle",
                    ctx.state.is_autonomous(&card.task_id),
                    UiAction::ToggleCardAutonomy(card.task_id.clone()),
                    ctx.is_hovered("card-autonomy-toggle"),
                    tokens,
                ))
                .child(Element::text(
                    format!("{} / {}", active_idx + 1, total),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.3,
                        color: tokens.text_muted,
                        align: TextAlign::Right,
                        wrap: false,
                    },
                )),
        );

    let artifact_title = ctx
        .state
        .artifacts_for_task(&card.task_id)
        .first()
        .map(|a| a.title.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_demo {
            "Stock check"
        } else {
            "View artifacts"
        });
    let artifact_pill_hovered = ctx.is_hovered("audit-artifact-pill");
    let artifact_pill = Element::row(Role::Button)
        .with_test_id("audit-artifact-pill")
        .with_label(artifact_title)
        .with_action(UiAction::OpenInspector {
            task_id: card.task_id.clone(),
            tab: InspectorTab::Artifacts,
        })
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if artifact_pill_hovered {
            tokens.bg_surface_hover
        } else {
            Color::rgba(1.0, 1.0, 1.0, 0.03)
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(Element::icon(IconKind::Layers, tokens.text_secondary, 12.0))
        .child(label(artifact_title, 11.5, FontWeight::Medium, tokens.text_primary))
        .child(Element::icon(IconKind::ArrowUpRight, tokens.text_muted, 11.0));

    let body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(paragraph(
            clean_inline_markdown(&card.summary),
            13.5,
            tokens.text_primary,
            1.45,
        ))
        .child(Element::row(Role::Region).with_style(LayoutStyle::row()).child(artifact_pill));

    let mut actions_section = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 14.0))
                .gap(10.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
                .child(Element::icon(IconKind::Sparkle, tokens.text_secondary, 12.0))
                .child(label("Pick work to start", 11.5, FontWeight::SemiBold, tokens.text_primary))
                .child(spacer())
                .child(label("Select one or more", 11.0, FontWeight::Regular, tokens.text_muted))
                .child(
                    Element::row(Role::Button)
                        .with_test_id("audit-select-all")
                        .with_label("Select all")
                        .with_action(UiAction::SelectAllAuditSuggestions)
                        .with_focusable(true)
                        .with_cursor(CursorKind::Pointer)
                        .with_style(LayoutStyle::row().px(6.0).py(2.0).shrink(0.0))
                        .with_radius(4.0)
                        .child(label("Select all", 11.0, FontWeight::Medium, tokens.accent_text)),
                ),
        );

    if let Some(t) = task {
        for act in &t.suggested_actions {
            let tid = format!("audit-action-{}", act.id);
            let checked = ctx.state.selected_audit_suggestions.contains(&act.id);
            let hovered = ctx.is_hovered(&tid);
            let checkbox = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(15.0)
                        .h(15.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(if checked {
                    tokens.accent_color
                } else {
                    Color::TRANSPARENT
                })
                .with_border(Border::new(
                    1.0,
                    if checked {
                        tokens.accent_color
                    } else {
                        tokens.border_strong
                    },
                ))
                .with_radius(4.0)
                .child(if checked {
                    Element::icon(IconKind::Check, tokens.text_on_accent, 10.0)
                } else {
                    Element::container(Role::Region)
                });

            let mut text_col = Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0))
                        .child(label(&act.label, 12.5, FontWeight::Medium, tokens.text_strong))
                        .child(label(
                            act.kind.to_ascii_uppercase(),
                            9.5,
                            FontWeight::SemiBold,
                            tokens.text_muted,
                        )),
                );
            if let Some(desc) = act.description.as_deref() {
                text_col = text_col.child(label(desc, 11.5, FontWeight::Regular, tokens.text_muted));
            }

            let row = Element::row(Role::Switch)
                .with_test_id(tid)
                .with_label(act.label.clone())
                .with_checked(Some(checked))
                .with_action(UiAction::ToggleAuditSuggestion(act.id.clone()))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .gap(10.0)
                        .align(Align::Start)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_radius(6.0)
                .child(checkbox)
                .child(text_col);
            actions_section = actions_section.child(row);
        }
    }

    let artifact_count = ctx.state.artifacts_for_task(&card.task_id).len();
    let artifact_label = if artifact_count == 1 || (artifact_count == 0 && is_demo) {
        "1 artifact".to_string()
    } else {
        format!("{artifact_count} artifacts")
    };
    let audit_note_has_text = !ctx.state.card_note_text.trim().is_empty();
    let audit_note_focused = ctx.state.active_input == TextInputTarget::CardNote
        || ctx.is_focused("audit-note-input");
    let audit_note_input = build_inline_textbox(
        "audit-note-input",
        &ctx.state.card_note_text,
        "Describe something else to start, or ask a follow-up...",
        audit_note_focused,
        12.0,
        UiAction::FocusInput(TextInputTarget::CardNote),
        tokens,
    );

    let audit_followup_dock = Element::column(Role::Region)
        .with_test_id("audit-note-dock")
        .with_label("Audit follow-up")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .gap(10.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
                .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 13.0))
                .child(audit_note_input)
                .child(send_button(
                    "audit-note-send",
                    audit_note_has_text,
                    false,
                    26.0,
                    UiAction::SubmitActiveInput,
                    ctx.is_hovered("audit-note-send"),
                    tokens,
                )),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
                .child(Element::icon(IconKind::Check, tokens.success, 11.0))
                .child(label("Completed", 11.0, FontWeight::Medium, tokens.success))
                .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
                .child(label(
                    project_name,
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
                .child(label(
                    artifact_label,
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );

    let has_selection = !ctx.state.selected_audit_suggestions.is_empty();
    let target_projects = ctx.state.available_target_projects();
    let selected_actions: Vec<&roger_protocol::OrchSuggestedAction> = task
        .map(|t| {
            t.suggested_actions
                .iter()
                .filter(|a| ctx.state.selected_audit_suggestions.contains(&a.id))
                .collect()
        })
        .unwrap_or_default();
    let effective_target_pid = task
        .and_then(|t| ctx.state.effective_audit_target_project_id(t, &selected_actions));
    let target_repo_label = effective_target_pid
        .as_deref()
        .and_then(|pid| ctx.state.project_name_for(Some(pid)))
        .unwrap_or_else(|| "No repo (Research)".to_string());
    let target_repo_chip_hovered = ctx.is_hovered("audit-target-repo-chip");
    let show_target_repo_row = !target_projects.is_empty();
    let target_repo_row = show_target_repo_row.then(|| {
        let mut row = Element::row(Role::Region)
            .with_test_id("audit-target-repo-row")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 8.0))
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                "Target repo",
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            ))
            .child(
                Element::row(Role::Button)
                    .with_test_id("audit-target-repo-chip")
                    .with_label(format!("Target repository: {target_repo_label}"))
                    .with_action(UiAction::ToggleAuditTargetRepoMenu)
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .h(24.0)
                            .px(8.0)
                            .gap(6.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if target_repo_chip_hovered {
                        tokens.bg_surface_hover
                    } else {
                        tokens.bg_elevated
                    })
                    .with_border(Border::new(
                        1.0,
                        if ctx.state.audit_target_repo_menu_open {
                            tokens.accent_border
                        } else {
                            tokens.border_medium
                        },
                    ))
                    .with_radius(6.0)
                    .child(label(
                        target_repo_label.clone(),
                        11.0,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ))
                    .child(Element::icon(
                        IconKind::ChevronDown,
                        tokens.text_muted,
                        9.5,
                    )),
            );
        if task.is_some_and(OrchTask::is_repoless) && effective_target_pid.is_none() {
            row = row.child(label(
                "Pick a repo to land code, or stay repo-less",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        row
    });

    let can_action_repo = task.is_some_and(|t| ctx.state.can_action_in_repo(t));
    let mut footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "deck-dismiss",
            "Done",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ))
        .child(button_with_kbd(
            "audit-activity",
            "Activity",
            ButtonVariant::Ghost,
            Some(IconKind::Activity),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Activity,
            },
            ctx.is_hovered("audit-activity"),
            ctx.is_focused("audit-activity"),
            tokens,
        ))
        .child(button_with_kbd(
            "audit-all-artifacts",
            format!("All artifacts ({artifact_count})"),
            ButtonVariant::Ghost,
            Some(IconKind::Layers),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Artifacts,
            },
            ctx.is_hovered("audit-all-artifacts"),
            ctx.is_focused("audit-all-artifacts"),
            tokens,
        ))
        .child(spacer());

    if can_action_repo {
        footer = footer.child(button_with_kbd(
            "audit-action-in-repo-btn",
            "Action in repo…",
            ButtonVariant::Secondary,
            Some(IconKind::Folder),
            None,
            None,
            UiAction::ToggleActionInRepoMenu,
            ctx.is_hovered("audit-action-in-repo-btn"),
            ctx.is_focused("audit-action-in-repo-btn"),
            tokens,
        ));
    }

    footer = footer
        .child(button_with_kbd(
            "audit-followup",
            "Ask follow-up",
            ButtonVariant::Secondary,
            Some(IconKind::MessageSquare),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Activity,
            },
            ctx.is_hovered("audit-followup"),
            ctx.is_focused("audit-followup"),
            tokens,
        ))
        .child(if has_selection {
            button_with_kbd(
                "audit-start-thread",
                "Start thread",
                ButtonVariant::Primary,
                Some(IconKind::ChevronRight),
                None,
                Some("⌘1"),
                UiAction::StartAuditThreads,
                ctx.is_hovered("audit-start-thread"),
                ctx.is_focused("audit-start-thread"),
                tokens,
            )
        } else {
            Element::row(Role::Button)
                .with_test_id("audit-start-thread")
                .with_label("Start thread")
                .with_style(
                    LayoutStyle::row()
                        .h(28.0)
                        .padding(Edges::xy(10.0, 0.0))
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.accent_color.with_alpha(0.55))
                .with_border(Border::new(1.0, tokens.accent_border))
                .with_radius(7.0)
                .with_action(UiAction::StartAuditThreads)
                .with_disabled(true)
                .with_focusable(false)
                .with_cursor(CursorKind::Default)
                .child(Element::icon(
                    IconKind::ChevronRight,
                    tokens.text_on_accent.with_alpha(0.8),
                    13.0,
                ))
                .child(label(
                    "Start thread",
                    12.0,
                    FontWeight::Medium,
                    tokens.text_on_accent.with_alpha(0.8),
                ))
                .child(kbd_chip("⌘1", true, tokens))
        });

    let mut card_el = base
        .child(head)
        .child(divider(tokens))
        .child(body)
        .child(divider(tokens))
        .child(actions_section);
    if let Some(row) = target_repo_row {
        card_el = card_el.child(divider(tokens)).child(row);
    }
    card_el = card_el
        .child(divider(tokens))
        .child(audit_followup_dock)
        .child(divider(tokens))
        .child(footer);

    if ctx.state.audit_target_repo_menu_open && show_target_repo_row {
        card_el = card_el.child(crate::overlays::build_audit_target_repo_popover(
            ctx.state,
            effective_target_pid.as_deref(),
            tokens,
            ctx.hovered_test_id,
        ));
    }
    if ctx.state.action_in_repo_menu_open && can_action_repo {
        card_el = card_el.child(crate::overlays::build_action_in_repo_popover(
            ctx.state,
            &card.task_id,
            tokens,
            ctx.hovered_test_id,
            AbsoluteInset {
                left: None,
                right: Some(22.0),
                top: None,
                bottom: Some(58.0),
            },
            Justify::End,
        ));
    }
    card_el
}

fn build_blocked_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let task = ctx.state.task_by_id(&card.task_id);
    let ticket = short_ticket_label(ctx.state, card);
    let blocker_title = task
        .and_then(|t| t.blocked_by.first())
        .map(|b| b.title.as_str())
        .unwrap_or("Another thread");
    let block_note = task
        .and_then(|t| t.block_note.as_deref())
        .unwrap_or_default();

    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(8.0))
                .child(
                    hstack(5.0)
                        .child(dot_el(tokens.text_muted, 6.0))
                        .child(label("Blocked", 11.0, FontWeight::SemiBold, tokens.text_muted)),
                )
                .child(label(ticket, 11.0, FontWeight::Medium, tokens.text_muted)),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(10.0))
                .child(autonomy_toggle(
                    "card-autonomy-toggle",
                    ctx.state.is_autonomous(&card.task_id),
                    UiAction::ToggleCardAutonomy(card.task_id.clone()),
                    ctx.is_hovered("card-autonomy-toggle"),
                    tokens,
                ))
                .child(Element::text(
                    format!("{} / {}", active_idx + 1, total),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.3,
                        color: tokens.text_muted,
                        align: TextAlign::Right,
                        wrap: false,
                    },
                )),
        );

    let blocker_pill = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(Color::rgba(1.0, 1.0, 1.0, 0.03))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(dot_el(tokens.warning, 6.0))
        .child(label(blocker_title, 11.5, FontWeight::SemiBold, tokens.text_strong))
        .child(label("Needs decision", 11.0, FontWeight::Medium, tokens.warning));

    let body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(4.0))
                .child(label("What this thread will do", 11.0, FontWeight::Medium, tokens.text_muted))
                .child(paragraph(
                    clean_inline_markdown(&card.summary),
                    13.5,
                    tokens.text_primary,
                    1.45,
                )),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(6.0))
                .child(label("Waiting for", 11.0, FontWeight::Medium, tokens.text_muted))
                .child(label(
                    "It stays on hold until every thread here is dealt with.",
                    11.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().align(Align::Center).gap(8.0))
                        .child(blocker_pill)
                        .child(label(
                            "Must be merged, closed, cancelled or discarded.",
                            11.0,
                            FontWeight::Regular,
                            tokens.text_muted,
                        )),
                ),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(4.0))
                .child(label("Note about waiting", 11.0, FontWeight::Medium, tokens.text_muted))
                .child(paragraph(block_note, 13.5, tokens.text_primary, 1.45)),
        );

    let footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(spacer())
        .child(button_with_kbd(
            "blocked-start-anyway",
            "Start anyway",
            ButtonVariant::Secondary,
            Some(IconKind::ChevronRight),
            None,
            None,
            UiAction::StartBlockedThread(card.task_id.clone()),
            ctx.is_hovered("blocked-start-anyway"),
            ctx.is_focused("blocked-start-anyway"),
            tokens,
        ))
        .child(button_with_kbd(
            "deck-dismiss",
            "Dismiss",
            ButtonVariant::Ghost,
            Some(IconKind::X),
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ));

    base.child(head)
        .child(divider(tokens))
        .child(body)
        .child(divider(tokens))
        .child(footer)
}

fn domain_pill(name: &str, count: &str, dot_color: Color, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Badge)
        .with_label(format!("{name} {count}"))
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(dot_el(dot_color, 6.0))
        .child(label(name, 11.0, FontWeight::Medium, tokens.text_primary))
        .child(label(count, 10.5, FontWeight::Regular, tokens.text_muted))
}

fn build_empty_deck_card(ctx: &RenderCtx<'_>, shadow: Shadow) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_test_id("active-deck-card")
        .with_label("All caught up")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(12.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(shadow)
        .child(
            hstack(8.0)
                .child(Element::icon(IconKind::Check, tokens.success, 16.0))
                .child(
                    Element::text(
                        "All caught up",
                        TextStyle {
                            font: FontKind::Sans,
                            size: 16.0,
                            weight: FontWeight::SemiBold,
                            line_height: 1.3,
                            color: tokens.text_strong,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .with_role(Role::Heading),
                ),
        )
        .child(divider(tokens))
        .child(paragraph(
            "Every active thread is running autonomously or waiting in Orbit.",
            13.0,
            tokens.text_secondary,
            1.45,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(8.0).shrink(0.0))
                .child(button_with_kbd(
                    "empty-open-orbit",
                    "Open 2.5D Orbit",
                    ButtonVariant::Secondary,
                    Some(IconKind::Orbit),
                    None,
                    None,
                    UiAction::SetCanvasMode(CanvasMode::Orbit25),
                    ctx.is_hovered("empty-open-orbit"),
                    ctx.is_focused("empty-open-orbit"),
                    tokens,
                )),
        )
}

fn build_threads_dock(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dock_top = 80.0;
    let dock_view = ctx.state.threads_dock_view;
    let elevated = dock_view != ThreadsDockView::Recent;

    let slack_hovered = ctx.is_hovered("slack-pill");
    let mut slack_btn = Element::row(Role::Button)
        .with_test_id("slack-pill")
        .with_label("Slack")
        .with_action(UiAction::ToggleSlackPanel)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(6.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .child(Element::icon(IconKind::MessageSquare, tokens.text_muted, 11.0))
        .child(label("Slack", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));
    if slack_hovered {
        slack_btn = slack_btn.with_background(tokens.bg_surface_hover);
    }

    let slack_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .justify(Justify::End)
                .align(Align::Center)
                .margin(Edges::new(0.0, 0.0, 6.0, 0.0))
                .shrink(0.0),
        )
        .child(slack_btn);

    let perf_header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(label(
            "Performance",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer())
        .child(Element::text(
            format!(
                "{}/{} slots",
                ctx.state.perf_slots_used, ctx.state.perf_slots_total
            ),
            TextStyle {
                font: FontKind::Mono,
                size: 10.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Right,
                wrap: false,
            },
        ));

    let show_cpu = ctx.state.perf_show_cpu;
    let show_gpu = ctx.state.perf_show_gpu;
    let show_ram = ctx.state.perf_show_ram;
    let any_perf_metric = show_cpu || show_gpu || show_ram;
    let visible_chip_count =
        (usize::from(show_cpu) + usize::from(show_gpu) + usize::from(show_ram)).max(1) as f32;
    let perf_row_w = if elevated { 284.0 } else { 260.0 };
    let chip_track_w =
        ((perf_row_w - 5.0 * (visible_chip_count - 1.0)) / visible_chip_count - 12.0).max(20.0);
    let cap_enabled = ctx.state.perf_auto_pause;

    let gpu_chip = match ctx.state.perf_gpu_pct {
        Some(pct) => build_perf_metric_chip(
            "GPU",
            &format!("{pct}%"),
            Some(f32::from(pct) / 100.0),
            0.85,
            chip_track_w,
            cap_enabled,
            tokens,
        ),
        None => build_perf_metric_chip(
            "GPU",
            "—",
            None,
            0.85,
            chip_track_w,
            cap_enabled,
            tokens,
        ),
    };

    let perf_hovered = ctx.is_hovered("perf-strip-btn");
    let perf_row = if ctx.state.perf_display_style == PerfDisplayStyle::Compact {
        let mut row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 6.0))
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .gap(6.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(6.0);
        if show_cpu {
            row = row.child(label(
                format!("CPU {}%", ctx.state.perf_cpu_pct),
                10.5,
                FontWeight::Medium,
                tokens.text_primary,
            ));
        }
        if show_gpu {
            let gpu_text = match ctx.state.perf_gpu_pct {
                Some(pct) => format!("GPU {pct}%"),
                None => "GPU —".to_string(),
            };
            row = row.child(label(
                gpu_text,
                10.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        if show_ram {
            row = row.child(label(
                format!("RAM {}%", ctx.state.perf_ram_pct),
                10.5,
                FontWeight::Medium,
                tokens.success,
            ));
        }
        if !any_perf_metric {
            row = row.child(label(
                "Metrics hidden",
                10.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        row
    } else {
        let mut row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(5.0));
        if show_cpu {
            row = row.child(build_perf_metric_chip(
                "CPU",
                &format!("{}%", ctx.state.perf_cpu_pct),
                Some(f32::from(ctx.state.perf_cpu_pct) / 100.0),
                0.90,
                chip_track_w,
                cap_enabled,
                tokens,
            ));
        }
        if show_gpu {
            row = row.child(gpu_chip);
        }
        if show_ram {
            row = row.child(build_perf_metric_chip(
                "RAM",
                &format!("{}%", ctx.state.perf_ram_pct),
                Some(f32::from(ctx.state.perf_ram_pct) / 100.0),
                0.85,
                chip_track_w,
                cap_enabled,
                tokens,
            ));
        }
        if !any_perf_metric {
            row = row.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(8.0, 6.0))
                            .align(Align::Center),
                    )
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(6.0)
                    .child(label(
                        "Metrics hidden",
                        10.5,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            );
        }
        row
    };

    let mut perf_strip = Element::column(Role::Button)
        .with_test_id("perf-strip-btn")
        .with_label(format!(
            "Performance: CPU {}%, RAM {}%, {}/{} slots",
            ctx.state.perf_cpu_pct,
            ctx.state.perf_ram_pct,
            ctx.state.perf_slots_used,
            ctx.state.perf_slots_total
        ))
        .with_action(UiAction::TogglePerfPopover)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(5.0)
                .padding(Edges::all(2.0))
                .margin(Edges::new(0.0, 0.0, if elevated { 4.0 } else { 10.0 }, 0.0))
                .shrink(0.0),
        )
        .with_radius(8.0)
        .child(perf_header)
        .child(perf_row);
    if ctx.state.perf_popover_open || perf_hovered {
        perf_strip = perf_strip.with_border(Border::new(1.0, tokens.accent_border));
    }

    let orbit_active = ctx.state.canvas_mode == CanvasMode::Orbit25;
    let next_canvas = if orbit_active {
        CanvasMode::Cards
    } else {
        CanvasMode::Orbit25
    };
    let orbit_btn_hovered = ctx.is_hovered("orbit-mode-toggle");
    let mut orbit_btn = Element::row(Role::Button)
        .with_test_id("orbit-mode-toggle")
        .with_label("Toggle Orbit 2.5D")
        .with_selected(orbit_active)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(5.0)
        .with_action(UiAction::SetCanvasMode(next_canvas))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Orbit,
            if orbit_btn_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted.with_alpha(0.55)
            },
            12.0,
        ));

    if orbit_btn_hovered {
        orbit_btn = orbit_btn.with_background(tokens.bg_surface_hover);
    }

    let failed_len = ctx.state.failed_tasks.len();
    let history_len = ctx.state.history_tasks.len();
    let (header_title, header_count) = match dock_view {
        ThreadsDockView::Recent => ("Threads", ctx.state.tasks.len()),
        ThreadsDockView::History => ("Thread history", history_len),
        ThreadsDockView::Failed => ("Failed / Cancelled", failed_len),
    };

    let mut threads_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(6.0)
                .margin(Edges::new(0.0, 0.0, 6.0, 0.0))
                .shrink(0.0),
        )
        .child(label(header_title, 11.0, FontWeight::Medium, tokens.text_primary))
        .child(label(
            format!("{header_count}"),
            10.0,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(spacer());

    if elevated {
        if dock_view == ThreadsDockView::Failed {
            threads_header = threads_header.child(label(
                "Last 7 days",
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        let refresh_hovered = ctx.is_hovered("dock-refresh-btn");
        let mut refresh_btn = Element::row(Role::Button)
            .with_test_id("dock-refresh-btn")
            .with_label("Refresh threads")
            .with_action(UiAction::ShowToast("Thread list refreshed".into()))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w(20.0)
                    .h(20.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(5.0)
            .child(Element::icon(
                IconKind::Refresh,
                if refresh_hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
                11.0,
            ));
        if refresh_hovered {
            refresh_btn = refresh_btn.with_background(tokens.bg_surface_hover);
        }
        threads_header = threads_header
            .child(refresh_btn)
            .child(
                Element::row(Role::Button)
                    .with_test_id("dock-collapse-history")
                    .with_label("Back to recent")
                    .with_action(UiAction::SetThreadsDockView(ThreadsDockView::Recent))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .w(20.0)
                            .h(20.0)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_radius(5.0)
                    .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0)),
            );
    } else {
        let collapse_hovered = ctx.is_hovered("dock-collapse-btn");
        let mut collapse_btn = Element::row(Role::Button)
            .with_test_id("dock-collapse-btn")
            .with_label("Collapse threads dock")
            .with_action(UiAction::ToggleThreadsDock)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w(22.0)
                    .h(22.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(5.0)
            .child(Element::icon(
                IconKind::ChevronDown,
                if collapse_hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
                11.0,
            ));
        if collapse_hovered {
            collapse_btn = collapse_btn.with_background(tokens.bg_surface_hover);
        }
        threads_header = threads_header.child(orbit_btn).child(collapse_btn);
    }

    let threads_list = match dock_view {
        ThreadsDockView::Failed => build_failed_threads_list(ctx),
        ThreadsDockView::History => build_history_threads_list(ctx),
        ThreadsDockView::Recent => build_grouped_threads_list(ctx),
    };

    let failed_active = dock_view == ThreadsDockView::Failed;
    let failed_hovered = ctx.is_hovered("dock-view-failed");
    let mut failed_btn = Element::row(Role::Button)
        .with_test_id("dock-view-failed")
        .with_label(format!("Failed / Cancelled ({failed_len})"))
        .with_action(UiAction::SetThreadsDockView(if failed_active {
            ThreadsDockView::Recent
        } else {
            ThreadsDockView::Failed
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(5.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .child(dot_el(tokens.danger, 5.0))
        .child(label(
            format!("Failed / Cancelled ({failed_len})"),
            10.0,
            if failed_active {
                FontWeight::SemiBold
            } else {
                FontWeight::Regular
            },
            if failed_active || failed_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if failed_active || failed_hovered {
        failed_btn = failed_btn.with_background(tokens.bg_surface_hover);
    }

    let right_footer_btn = if elevated {
        let back_hovered = ctx.is_hovered("dock-view-recent");
        Element::row(Role::Button)
            .with_test_id("dock-view-recent")
            .with_label(format!("Back to recent ({})", ctx.state.tasks.len()))
            .with_action(UiAction::SetThreadsDockView(ThreadsDockView::Recent))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(8.0)
                    .align(Align::Center)
                    .gap(4.0)
                    .shrink(0.0),
            )
            .with_background(if back_hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            })
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(6.0)
            .child(label(
                format!("Back to recent ({})", ctx.state.tasks.len()),
                10.0,
                FontWeight::Medium,
                tokens.text_primary,
            ))
    } else {
        let hist_hovered = ctx.is_hovered("dock-view-history");
        let mut btn = Element::row(Role::Button)
            .with_test_id("dock-view-history")
            .with_label(format!("History ({history_len})"))
            .with_action(UiAction::SetThreadsDockView(ThreadsDockView::History))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(5.0)
                    .align(Align::Center)
                    .gap(5.0)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .child(Element::icon(IconKind::RotateCcw, tokens.text_muted, 10.0))
            .child(label(
                format!("History ({history_len})"),
                10.0,
                FontWeight::Regular,
                if hist_hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
            ));
        if hist_hovered {
            btn = btn.with_background(tokens.bg_surface_hover);
        }
        btn
    };

    let dock_footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .padding(Edges::new(6.0, 2.0, 0.0, 2.0))
                .shrink(0.0),
        )
        .child(failed_btn)
        .child(right_footer_btn);

    if elevated {
        let card_style = LayoutStyle::column()
            .w_full()
            .grow(1.0)
            .shrink(1.0)
            .min_h(0.0)
            .padding(Edges::all(10.0))
            .gap(4.0)
            .clip();
        let card = Element::column(Role::Region)
            .with_test_id("threads-history-card")
            .with_label(header_title)
            .with_style(card_style)
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(12.0)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 8.0,
                blur: 24.0,
                spread: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.36),
            })
            .child(perf_strip)
            .child(divider(tokens))
            .child(threads_header)
            .child(threads_list)
            .child(divider(tokens))
            .child(dock_footer);

        return Element::column(Role::Region)
            .with_test_id("threads-sidebar")
            .with_label("Threads dock")
            .with_style(
                LayoutStyle::column()
                    .pos_absolute(AbsoluteInset::new(
                        Some(dock_top),
                        Some(16.0),
                        Some(16.0),
                        None,
                    ))
                    .w(308.0)
                    .clip(),
            )
            .child(slack_row)
            .child(card);
    }

    Element::column(Role::Region)
        .with_test_id("threads-sidebar")
        .with_label("Threads dock")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::new(Some(dock_top), Some(16.0), Some(16.0), None))
                .w(264.0)
                .clip(),
        )
        .child(slack_row)
        .child(perf_strip)
        .child(threads_header)
        .child(threads_list)
        .child(dock_footer)
}

fn build_perf_metric_chip(
    name: &str,
    value_text: &str,
    pct: Option<f32>,
    cap_frac: f32,
    chip_track_w: f32,
    cap_enabled: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let top_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(3.0).align(Align::Center))
        .child(label(name, 9.5, FontWeight::Medium, tokens.text_muted))
        .child(spacer())
        .child(label(
            value_text,
            10.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));

    let mut track = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().h(3.0).shrink(0.0).clip())
        .with_background(tokens.bg_surface_active)
        .with_radius(1.5);

    if let Some(ratio) = pct.map(|p| p.clamp(0.0, 1.0)) {
        if ratio > 0.0 {
            track = track.child(
                Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .width(Dim::Percent(ratio * 100.0))
                            .h_full(),
                    )
                    .with_background(tokens.success)
                    .with_radius(1.5),
            );
        }
    }

    let tick_right = ((1.0 - cap_frac).clamp(0.0, 1.0) * chip_track_w.min(68.0)).max(2.0);
    let tick_color = if cap_enabled {
        tokens.text_secondary
    } else {
        tokens.text_secondary.with_alpha(0.4)
    };
    let cap_tick = Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .pos_absolute(AbsoluteInset::tr(0.0, tick_right))
                .w(1.5)
                .h(5.0)
                .shrink(0.0),
        )
        .with_background(tick_color)
        .with_radius(1.0);

    let track_wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(track)
        .child(cap_tick);

    Element::column(Role::Region)
        .with_label(format!("{name} {value_text}"))
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::new(5.0, 6.0, 5.0, 6.0))
                .gap(4.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.65))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(top_row)
        .child(track_wrap)
}

fn build_collapsed_dock_bar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_quiet_light = is_quiet_light_orbit(ctx);
    let cards_count = ctx.state.deck_cards().len();
    let working_count = ctx.state.tasks.iter().filter(|t| t.status.is_active()).count();
    let blocked_count = ctx
        .state
        .tasks
        .iter()
        .filter(|t| !t.blocked_by.is_empty())
        .count();

    let slack_hovered = ctx.is_hovered("slack-pill");
    let mut slack_btn = Element::row(Role::Button)
        .with_test_id("slack-pill")
        .with_label("Slack")
        .with_action(UiAction::ToggleSlackPanel)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .child(Element::icon(IconKind::MessageSquare, tokens.text_muted, 11.0))
        .child(label("Slack", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));
    if slack_hovered {
        slack_btn = slack_btn.with_background(tokens.bg_surface_hover);
    }

    let expand_hovered = ctx.is_hovered("dock-expand-btn");
    let mut summary_pill = Element::row(Role::Button)
        .with_test_id("dock-expand-btn")
        .with_label("Expand threads dock")
        .with_action(UiAction::ToggleThreadsDock)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .child(
            hstack(5.0)
                .child(dot_el(tokens.warning, 5.5))
                .child(label(
                    format!("{cards_count} cards"),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        )
        .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(
            hstack(5.0)
                .child(dot_el(tokens.success, 5.5))
                .child(label(
                    format!("{working_count} working"),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        )
        .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(
            hstack(5.0)
                .child(dot_el(tokens.text_muted, 5.5))
                .child(label(
                    format!("{blocked_count} blocked"),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        )
        .child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));

    if is_quiet_light {
        if expand_hovered {
            summary_pill = summary_pill.with_background(tokens.bg_surface_hover);
        }
    } else {
        summary_pill = summary_pill
            .with_background(if expand_hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(Border::new(1.0, tokens.border_subtle));
    }

    Element::column(Role::Region)
        .with_test_id("threads-dock-collapsed")
        .with_label("Collapsed threads dock")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::br(if is_quiet_light { 22.0 } else { 18.0 }, 16.0))
                .align(Align::End)
                .gap(if is_quiet_light { 22.0 } else { 8.0 }),
        )
        .child(slack_btn)
        .child(summary_pill)
}

fn build_failed_threads_list(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_demo = ctx.state.connection.is_demo();
    let mut list = Element::column(Role::List)
        .with_test_id("threads-list")
        .with_label("Failed threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .gap(4.0)
                .clip(),
        );
    if ctx.state.failed_tasks.is_empty() {
        return list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 12.0)))
                .child(label(
                    "No failed or cancelled threads",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }
    for task in &ctx.state.failed_tasks {
        let tid = format!("task-row-{}", task.id);
        let hovered = ctx.is_hovered(&tid);
        let key = task
            .work_key
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ROGER-{}", task.ticket_number));
        let is_failed = task.status == OrchTaskStatus::Failed;
        let dot_color = if is_failed {
            tokens.danger
        } else {
            tokens.text_muted
        };
        let status_word = if is_failed { "Failed" } else { "Cancelled" };
        let proj = ctx
            .state
            .project_name_for(task.project_id.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if is_demo {
                    Some("Pixel Fruit Shop".to_string())
                } else {
                    None
                }
            });
        let subtitle = match (
            proj.as_deref(),
            task.error.as_deref().filter(|s| !s.is_empty()),
        ) {
            (Some(p), Some(err)) => format!("{status_word} · {p} · {}", truncate_chars(err, 26)),
            (Some(p), None) => format!("{status_word} · {p}"),
            (None, Some(err)) => format!("{status_word} · {}", truncate_chars(err, 28)),
            (None, None) => status_word.to_string(),
        };
        let raw_age = task
            .acknowledged_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("now");
        let age = if raw_age == "denied" {
            "now"
        } else {
            raw_age.trim_end_matches(" ago")
        };
        let mut row = Element::row(Role::ListItem)
            .with_test_id(tid)
            .with_label(task.title.clone())
            .with_action(UiAction::OpenInspector {
                task_id: task.id.clone(),
                tab: InspectorTab::Activity,
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(7.0, 6.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .child(dot_el(dot_color, 6.0))
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0).clip())
                    .child(label(
                        format!("{key}: {}", truncate_chars(&task.title, 28)),
                        11.0,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ))
                    .child(label(subtitle, 9.5, FontWeight::Regular, tokens.text_muted)),
            )
            .child(label(age, 9.5, FontWeight::Regular, tokens.text_muted));
        if hovered {
            row = row.with_background(tokens.bg_surface_hover);
        }
        list = list.child(row);
    }
    list
}

fn build_history_threads_list(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_demo = ctx.state.connection.is_demo();
    let mut list = Element::column(Role::List)
        .with_test_id("threads-list")
        .with_label("Thread history")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .gap(4.0)
                .clip(),
        );
    if ctx.state.history_tasks.is_empty() {
        return list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 12.0)))
                .child(label(
                    "No completed threads yet",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }
    for task in &ctx.state.history_tasks {
        let tid = format!("task-row-{}", task.id);
        let hovered = ctx.is_hovered(&tid);
        let key = task
            .work_key
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ROGER-{}", task.ticket_number));
        let proj = ctx
            .state
            .project_name_for(task.project_id.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if is_demo {
                    Some("Pixel Fruit Shop".to_string())
                } else {
                    None
                }
            });
        let subtitle = match proj {
            Some(p) => format!("Merged · {p}"),
            None => "Merged".to_string(),
        };
        let age = task
            .merged_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("done")
            .trim_end_matches(" ago");
        let mut row = Element::row(Role::ListItem)
            .with_test_id(tid)
            .with_label(task.title.clone())
            .with_action(UiAction::OpenInspector {
                task_id: task.id.clone(),
                tab: InspectorTab::Activity,
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(7.0, 6.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .child(dot_el(tokens.merged, 6.0))
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0).clip())
                    .child(label(
                        format!("{key}: {}", truncate_chars(&task.title, 28)),
                        11.0,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ))
                    .child(label(subtitle, 9.5, FontWeight::Regular, tokens.text_muted)),
            )
            .child(label(age, 9.5, FontWeight::Regular, tokens.text_muted));
        if hovered {
            row = row.with_background(tokens.bg_surface_hover);
        }
        list = list.child(row);
    }
    list
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadGroup {
    Plan,
    Decision,
    Approval,
    Review,
    Working,
    Blocked,
}

fn classify_thread_group(state: &AppState, task: &OrchTask) -> ThreadGroup {
    // Live permission/approval gates remain in Approval; otherwise a running/testing/shipping
    // thread stays in Working even if a stale pending plan or decision card still exists.
    if task.status == OrchTaskStatus::NeedsApproval {
        return ThreadGroup::Approval;
    }
    if task.status.is_live() {
        return ThreadGroup::Working;
    }
    if task.is_blocked() {
        return ThreadGroup::Blocked;
    }
    let has_pending_plan = state
        .decisions
        .iter()
        .any(|d| d.task_id == task.id && d.status == "pending" && d.kind == "plan");
    if has_pending_plan || task.work_stage == "plan" {
        return ThreadGroup::Plan;
    }
    if task.status == OrchTaskStatus::NeedsDecision {
        return ThreadGroup::Decision;
    }
    if task.status == OrchTaskStatus::ReadyToShip
        || (task.status == OrchTaskStatus::Completed && task.merged_at.is_none())
    {
        return ThreadGroup::Review;
    }
    if task.status.is_active() {
        return ThreadGroup::Working;
    }
    ThreadGroup::Blocked
}

fn build_grouped_threads_list(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let groups: [(ThreadGroup, &str, Option<Color>); 6] = [
        (ThreadGroup::Plan, "PLAN", Some(tokens.success)),
        (ThreadGroup::Decision, "DECISION", Some(tokens.warning)),
        (ThreadGroup::Approval, "APPROVAL", Some(tokens.danger)),
        (ThreadGroup::Review, "REVIEW", Some(tokens.accent_text)),
        (ThreadGroup::Working, "WORKING", None),
        (ThreadGroup::Blocked, "BLOCKED", None),
    ];

    let mut list = Element::column(Role::List)
        .with_test_id("threads-list")
        .with_label("Threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .gap(if ctx.state.threads_dock_view == ThreadsDockView::Recent {
                    7.0
                } else {
                    4.0
                })
                .clip(),
        );

    if ctx.state.tasks.is_empty() {
        return list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 12.0)))
                .child(label(
                    "No active threads",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        );
    }

    for (group_kind, heading_text, dot_color) in groups {
        let matching: Vec<(usize, &OrchTask)> = ctx
            .state
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| classify_thread_group(ctx.state, t) == group_kind)
            .collect();

        if matching.is_empty() {
            continue;
        }

        let group_key = heading_text.to_ascii_lowercase();
        let group_tid = format!("thread-group-{group_key}");
        let collapsed = ctx
            .state
            .collapsed_thread_groups
            .iter()
            .any(|g| g == &group_key);

        let mut header = Element::row(Role::Button)
            .with_test_id(group_tid)
            .with_label(format!("{heading_text} {}", matching.len()))
            .with_action(UiAction::ToggleThreadGroup(group_key))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(2.0)
                    .py(1.0)
                    .align(Align::Center)
                    .gap(5.0)
                    .shrink(0.0),
            )
            .with_radius(4.0)
            .child(Element::icon(
                if collapsed {
                    IconKind::ChevronRight
                } else {
                    IconKind::ChevronDown
                },
                tokens.text_muted,
                9.0,
            ));

        if let Some(color) = dot_color {
            header = header.child(dot_el(color, 5.0));
        }

        header = header
            .child(label(
                heading_text,
                9.5,
                FontWeight::SemiBold,
                tokens.text_muted,
            ))
            .child(spacer())
            .child(label(
                format!("{}", matching.len()),
                9.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));

        let mut section = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
            .child(header);

        if !collapsed {
            for (task_idx, task) in matching {
                section = section.child(build_thread_row(ctx, task, task_idx as u8));
            }
        }

        list = list.child(section);
    }

    list
}

fn build_thread_row(ctx: &RenderCtx<'_>, task: &OrchTask, bot_index: u8) -> Element {
    let tokens = ctx.tokens;
    let test_id = format!("task-row-{}", task.id);
    let selected = ctx.state.canvas_mode == CanvasMode::Cards
        && ctx.state.selected_task_id.as_deref() == Some(task.id.as_str());
    let hovered = ctx.is_hovered(&test_id);
    let key = task
        .work_key
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("ROGER-{}", task.ticket_number));
    let is_blocked = !task.blocked_by.is_empty();
    let subtitle = if is_blocked {
        let blocker = task
            .blocked_by
            .first()
            .map(|b| b.title.as_str())
            .unwrap_or("blocker");
        format!("Waiting for {blocker}")
    } else if task.status.is_active() {
        if task.model.is_empty() {
            "Building".to_string()
        } else {
            format!("Building · {}", task.model)
        }
    } else if task.model.is_empty() {
        task.status.label().to_string()
    } else {
        format!("{} · {}", task.status.label(), task.model)
    };

    let line1 = label(
        format!("{key}: {}", truncate_chars(&task.title, 28)),
        11.0,
        FontWeight::Medium,
        if selected {
            tokens.text_strong
        } else {
            tokens.text_primary
        },
    );
    let line2 = label(subtitle, 9.5, FontWeight::Regular, tokens.text_muted);

    let mut text_col = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .clip(),
        )
        .child(line1)
        .child(line2);

    if is_blocked {
        let why_tid = format!("blocked-why-{}", task.id);
        let start_tid = format!("blocked-start-{}", task.id);
        let actions = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
            .child(
                Element::row(Role::Button)
                    .with_test_id(why_tid.clone())
                    .with_label("Why?")
                    .with_action(UiAction::OpenBlockedCard(task.id.clone()))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(LayoutStyle::row().h(18.0).px(6.0).align(Align::Center).shrink(0.0))
                    .with_background(if ctx.is_hovered(&why_tid) {
                        tokens.bg_surface_active
                    } else {
                        tokens.bg_surface_hover
                    })
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(4.0)
                    .child(label("Why?", 9.5, FontWeight::Medium, tokens.text_primary)),
            )
            .child(
                Element::row(Role::Button)
                    .with_test_id(start_tid.clone())
                    .with_label("Start anyway")
                    .with_action(UiAction::StartBlockedThread(task.id.clone()))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(LayoutStyle::row().h(18.0).px(6.0).align(Align::Center).shrink(0.0))
                    .with_background(if ctx.is_hovered(&start_tid) {
                        tokens.warning.with_alpha(0.24)
                    } else {
                        tokens.warning.with_alpha(0.14)
                    })
                    .with_border(Border::new(1.0, tokens.warning.with_alpha(0.35)))
                    .with_radius(4.0)
                    .child(label("Start anyway", 9.5, FontWeight::Medium, tokens.warning)),
            );
        text_col = text_col.child(actions);
    }

    let mut row = Element::row(Role::ListItem)
        .with_test_id(test_id)
        .with_label(task.title.clone())
        .with_selected(selected)
        .with_action(UiAction::OpenInspector {
            task_id: task.id.clone(),
            tab: InspectorTab::Activity,
        })
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(7.0, 5.0))
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .child(Element::pixel_art(PixelSpriteKind::CrewBot(bot_index), 16.0))
        .child(text_col);

    if selected {
        row = row.with_background(tokens.bg_selected);
    } else if hovered {
        row = row.with_background(tokens.bg_surface_hover);
    }

    row
}

fn build_linear_pill(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered("linear-pill");
    let mut pill = Element::row(Role::Button)
        .with_test_id("linear-pill")
        .with_label(ctx.state.linear_summary.clone())
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(50.0, 16.0))
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleLinearPane)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::TicketInReview, tokens.accent_text, 12.0))
        .child(label(
            &ctx.state.linear_summary,
            11.0,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));

    if hovered {
        pill = pill.with_background(tokens.bg_surface_hover);
    }
    pill
}

fn build_bottom_left_controls(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let settings_btn = frameless_icon_text_btn(
        "open-settings-btn",
        "Settings",
        IconKind::Settings,
        UiAction::OpenSettings(SettingsSection::General),
        ctx.is_hovered("open-settings-btn"),
        tokens,
    );

    let models_btn = frameless_icon_text_btn(
        "open-models-btn",
        "Models",
        IconKind::Cpu,
        UiAction::OpenSetup(SetupStep::Models),
        ctx.is_hovered("open-models-btn"),
        tokens,
    );

    let mut row = Element::row(Role::Region)
        .with_test_id("bottom-left-controls")
        .with_label("Bottom left controls")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(16.0, 16.0))
                .align(Align::Center)
                .gap(6.0),
        )
        .child(settings_btn)
        .child(models_btn);

    if let Some(dev_update) =
        derive_dev_backend_update_display(Some(&ctx.state.dev_backend_status))
    {
        row = row.child(build_dev_backend_pill(
            &dev_update,
            ctx.is_hovered("dev-backend-pill"),
            tokens,
        ));
    }

    row
}

fn build_dev_backend_pill(
    display: &DevBackendUpdateDisplay,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let (bg, border_color, lead_icon, lead_color, tail_icon, tail_color) = if display.is_error {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            tokens.danger,
            IconKind::AlertTriangle,
            tokens.danger,
            Some(IconKind::ArrowUp),
            tokens.accent_text,
        )
    } else if display.busy {
        (
            tokens.bg_surface,
            tokens.border_medium,
            IconKind::Refresh,
            tokens.text_secondary,
            None,
            tokens.accent_text,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if hovered {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::ArrowUp),
            tokens.accent_text,
        )
    };

    let mut pill = Element::row(Role::Button)
        .with_test_id("dev-backend-pill")
        .with_label(&display.aria_label)
        .with_disabled(display.busy)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .child(Element::icon(lead_icon, lead_color, 13.0))
        .child(label(
            &display.label,
            11.5,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    if let Some(error) = &display.error {
        // why: beside the other buttons, a pill this long would cover the composer.
        pill.style = pill.style.pos_absolute(AbsoluteInset::bl(72.0, 0.0));
        pill = pill.child(label(
            truncate_chars(error, MAX_DEV_ERROR_CHARS),
            11.5,
            FontWeight::Regular,
            tokens.text_secondary,
        ));
    }

    if let Some(tail) = tail_icon {
        pill = pill.child(Element::icon(tail, tail_color, 13.0));
    }

    if !display.busy {
        pill = pill
            .with_action(UiAction::ReloadDevBackend)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer);
    }

    pill
}

fn frameless_icon_text_btn(
    test_id: &str,
    text: &str,
    icon: IconKind,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 14.0))
        .child(label(text, 11.0, FontWeight::Regular, fg));

    if hovered {
        el = el.with_background(tokens.bg_surface_hover);
    }
    el
}

fn build_launcher_bar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let composer_focused = ctx.is_focused("launcher-input");
    let can_send = !ctx.state.composer_text.trim().is_empty();

    let attach_hovered = ctx.is_hovered("launcher-attach");
    let mut attach_btn = Element::row(Role::Button)
        .with_test_id("launcher-attach")
        .with_label("Attach")
        .with_tooltip("Attach files")
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(14.0)
        .with_action(UiAction::ShowToast(
            "Attach files from your workspace".into(),
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Paperclip,
            if attach_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            14.0,
        ));
    if attach_hovered {
        attach_btn = attach_btn.with_background(tokens.bg_surface_hover);
    }

    let input = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .min_h(30.0)
                .px(4.0)
                .py(4.0)
                .justify(Justify::Center),
        )
        .child(
            text_field(
                ctx.ui,
                "launcher-input",
                FieldProps {
                    value: Some(&ctx.state.composer_text),
                    placeholder: "Ask for something to be done...",
                    lines: 1..=8,
                    on_submit: Some(UiAction::SubmitComposer),
                    spans: composer_spans(&ctx.state.composer_text, tokens),
                    catch_all: ctx.state.active_input == TextInputTarget::Launcher,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_action(UiAction::FocusInput(TextInputTarget::Launcher))
            .with_style(LayoutStyle::default().w_full()),
        );

    let auto_active = ctx.state.autonomous_mode;
    let auto_hovered = ctx.is_hovered("autonomous-toggle");
    let (auto_bg, auto_border, auto_fg) = if auto_active {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if auto_hovered {
        (
            tokens.bg_surface_hover,
            tokens.border_medium,
            tokens.text_primary,
        )
    } else {
        (
            Color::rgba(1.0, 1.0, 1.0, 0.03),
            tokens.border_subtle,
            tokens.text_secondary,
        )
    };

    let auto_pill = Element::row(Role::Switch)
        .with_test_id("autonomous-toggle")
        .with_label("Autonomous")
        .with_selected(auto_active)
        .with_checked(Some(auto_active))
        .with_action(UiAction::ToggleAutonomous)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(auto_bg)
        .with_border(Border::new(1.0, auto_border))
        .with_radius(999.0)
        .child(Element::icon(IconKind::Bolt, auto_fg, 12.0))
        .child(label("Autonomous", 11.0, FontWeight::Medium, auto_fg));

    let is_no_repo = ctx.state.selected_project.as_deref() == Some(NO_REPO_PROJECT_ID);
    let repo_label = if is_no_repo {
        "No repo"
    } else {
        ctx.state.selected_project.as_deref().unwrap_or("Auto")
    };
    let repo_active = ctx.state.repo_popover_open || ctx.state.selected_project.is_some();
    let repo_hovered = ctx.is_hovered("repo-chip");
    let (repo_bg, repo_border, repo_fg) = if repo_active {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if repo_hovered {
        (
            tokens.bg_surface_hover,
            tokens.border_medium,
            tokens.text_primary,
        )
    } else {
        (
            Color::rgba(1.0, 1.0, 1.0, 0.03),
            tokens.border_subtle,
            tokens.text_secondary,
        )
    };

    let project_pill = Element::row(Role::Button)
        .with_test_id("repo-chip")
        .with_label(repo_label)
        .with_action(UiAction::ToggleRepoPopover)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(repo_bg)
        .with_border(Border::new(1.0, repo_border))
        .with_radius(999.0)
        .child(Element::icon(IconKind::Folder, repo_fg, 11.0))
        .child(label(repo_label, 11.0, FontWeight::Medium, repo_fg));

    let send_btn = send_button(
        "launcher-send",
        can_send,
        false,
        30.0,
        UiAction::SubmitComposer,
        ctx.is_hovered("launcher-send"),
        tokens,
    );

    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let left_reserved = 196.0;
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let right_reserved = if is_dock_expanded(ctx) {
        if elevated_dock {
            328.0
        } else {
            284.0
        }
    } else {
        248.0
    };
    let available_w = (stage_w - left_reserved - right_reserved).max(320.0);
    let pill_w = available_w.min(640.0);
    let centered_left = (stage_w - pill_w) * 0.5;
    let max_left = (stage_w - right_reserved - pill_w).max(left_reserved);
    let pill_left = centered_left.clamp(left_reserved, max_left);

    Element::row(Role::Region)
        .with_test_id("launcher-pill")
        .with_label("Orchestrator launcher")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(14.0, pill_left))
                .w(pill_w)
                .min_h(46.0)
                .padding(Edges::new(7.0, 8.0, 7.0, 10.0))
                .align(Align::End)
                .gap(6.0)
                .shrink(0.0),
        )
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: "launcher-input".into(),
        }))
        .accepts_files()
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if composer_focused || ctx.ui.drag.is_over("launcher-pill") {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(23.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 14.0,
            blur: 38.0,
            spread: 0.0,
            color: tokens.shadow_pill,
        })
        .child(attach_btn)
        .child(input)
        .child(auto_pill)
        .child(project_pill)
        .child(send_btn)
}

fn build_status_toast(toast: &str, variant: ToastVariant, tokens: &ResolvedTokens) -> Element {
    let (border_color, icon_kind, icon_color) = match variant {
        ToastVariant::Info => (tokens.accent_border, IconKind::Info, tokens.accent_text),
        ToastVariant::Success => (
            tokens.success.with_alpha(0.55),
            IconKind::Check,
            tokens.success,
        ),
        ToastVariant::Warning => (
            tokens.warning.with_alpha(0.55),
            IconKind::AlertTriangle,
            tokens.warning,
        ),
        ToastVariant::Error => (tokens.danger, IconKind::AlertTriangle, tokens.danger),
    };

    Element::row(Role::Alert)
        .with_test_id("status-toast")
        .with_label(toast)
        .with_style(
            LayoutStyle::row()
                .max_w(520.0)
                .px(12.0)
                .py(5.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 20.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
        .child(Element::icon(icon_kind, icon_color, 12.0))
        .child(label(toast, 11.0, FontWeight::Medium, tokens.text_primary))
}

fn build_inline_textbox(
    test_id: &str,
    value: &str,
    placeholder: &str,
    focused: bool,
    font_size: f32,
    action: UiAction,
    tokens: &ResolvedTokens,
) -> Element {
    let caret = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(1.5).h(font_size + 3.0).shrink(0.0))
        .with_background(tokens.accent_color)
        .with_radius(1.0);

    let mut el = Element::row(Role::TextBox)
        .with_test_id(test_id)
        .with_label(placeholder)
        .with_value(value.to_string())
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Text)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .min_h(24.0)
                .gap(2.0)
                .align(Align::Center)
                .clip(),
        );

    if value.is_empty() {
        if focused {
            el = el.child(caret);
        }
        el = el.child(label(
            placeholder,
            font_size,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    } else {
        el = el.child(label(
            value,
            font_size,
            FontWeight::Regular,
            tokens.text_primary,
        ));
        if focused {
            el = el.child(caret);
        }
    }

    el
}

fn clean_inline_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

fn dot_el(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}

fn card_dot_color(kind: DeckCardKind, tokens: &ResolvedTokens) -> Color {
    match kind {
        DeckCardKind::Plan => tokens.success,
        DeckCardKind::Decision => tokens.warning,
        DeckCardKind::Permission => tokens.danger,
        DeckCardKind::Review => tokens.accent_text,
        DeckCardKind::Audit => tokens.warning,
        DeckCardKind::Blocked => tokens.text_muted,
    }
}

fn short_ticket_label(state: &AppState, card: &DeckCard) -> String {
    state
        .task_by_id(&card.task_id)
        .and_then(|t| t.work_key.as_deref())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("ROGER-{}", card.ticket_number))
}

/// The answers to the question on screen, ending with one in the user's own words.
fn decision_option_list(ctx: &RenderCtx<'_>, dec: &OrchDecision, name: &str) -> Element {
    let tokens = ctx.tokens;
    let question_id = ctx.state.current_question_id(dec);
    let question = dec.questions.iter().find(|q| q.id == question_id);
    let options = question.map_or(&dec.options, |question| &question.options);
    let allow_custom = question.is_none_or(|question| question.allow_custom);
    let selected =
        |option_id: &str| ctx.state.is_option_selected(&dec.id, question_id, option_id);

    let mut list = Element::column(Role::List)
        .with_label(name)
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .child(divider(tokens));
    for (i, opt) in options.iter().enumerate() {
        if i > 0 {
            list = list.child(divider(tokens));
        }
        let opt_id = format!("option-{}-{}", dec.id, opt.id);
        list = list.child(flat_radio_option(
            &opt_id,
            &opt.label,
            opt.description.as_deref(),
            opt.recommended,
            selected(&opt.id),
            UiAction::SelectDecisionOption {
                decision_id: dec.id.clone(),
                option_id: opt.id.clone(),
            },
            ctx.is_hovered(&opt_id),
            tokens,
        ));
    }
    if !allow_custom {
        return list;
    }
    if !options.is_empty() {
        list = list.child(divider(tokens));
    }
    let other_id = format!("option-{}-other", dec.id);
    let writing = selected(PLAN_OTHER_OPTION_ID);
    list = list.child(flat_radio_option(
        &other_id,
        "Something else",
        Some("Write your own answer."),
        false,
        writing,
        UiAction::from(CardsAction::PickOption {
            decision_id: dec.id.clone(),
            question_id: question_id.to_string(),
            option_id: None,
        }),
        ctx.is_hovered(&other_id),
        tokens,
    ));
    if writing {
        let custom_focused = ctx.state.active_input == TextInputTarget::CustomDecision
            || ctx.is_focused("decision-custom-input");
        let custom_box = build_inline_textbox(
            "decision-custom-input",
            &ctx.state.custom_decision_text,
            "Type your custom instructions...",
            custom_focused,
            12.5,
            UiAction::FocusInput(TextInputTarget::CustomDecision),
            tokens,
        )
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(32.0)
                .padding(Edges::xy(10.0, 6.0))
                .gap(2.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if custom_focused {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(7.0);
        let custom_wrap = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(0.0, 22.0, 12.0, 48.0))
                    .shrink(0.0),
            )
            .child(custom_box);
        list = list.child(custom_wrap);
    }
    list
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}
