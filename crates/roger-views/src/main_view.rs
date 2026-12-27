use roger_core::{
    compute_orbit_scene, derive_dev_backend_update_display, Border, CanvasMode, CanvasStyle,
    CardsAction, Color, CursorKind, DevBackendUpdateDisplay, Ease, Edges, FontKind, FontWeight,
    IconKind, InspectorTab, OrbitBotInput, OrbitMood, OrbitPlanetInput, OrbitPose,
    OrbitSceneParams, PaintCommand, PixelSpriteKind, Rect, ResolvedTokens, RobotFace, Role, ScrollAxis,
    SettingsSection, SetupStep, Shadow, Size, TextAlign, TextInputTarget, TextStyle, ThemeMode,
    ThreadsDockView, UiAction,
};
use roger_core::orbit::{
    OrbitBotEffect, ARRIVAL_MS, DEPARTURE_MS, FLIGHT_MS, NOD_MS, QUIET_REST,
};
use roger_kit::{
    autonomy_toggle, button_with_kbd, divider, flat_radio_option, hstack, label,
    paragraph, rich::MarkdownView, scroll_area, scroll_axis, scroll_into_view, spacer,
    tooltip_layer, ButtonVariant,
    Interaction,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    ArtifactCommand, OrchDecision, OrchPlanSideChat, OrchTask,
};
use crate::features::chats::{decision_chat, discuss_button};
use crate::features::cards::{
    beside_side_chat, shown_side_chat, plan_edit_button, plan_editor,
    build_approval_card, build_blocked_card, build_card_strip, build_failed_card, build_mcp_setup_card, hold_bar, hold_buttons, build_decision_artifact_stage,
    build_permission_card, build_plan_artifact_stage, build_reply_card, build_results_card,
    build_review_card, card_names, flat_composer, note_dock, plan_reply_pane, plan_reply_strip, step_note, unblocked_strip, under_parent,
    unmerged_bar, CardNames, plan_sections, ticket_context,
};
use roger_state::logic::threads::assignments::{assigned_issue_key, thread_ticket_id};
use roger_state::logic::threads::threads_hud::compute_threads_dock_layout;
use roger_state::logic::plan::plan_card::{
    format_revise_plan_label, plan_questions, PLAN_OTHER_OPTION_ID,
};
use roger_state::logic::plan::plan_sections::find_display_section_by_heading;
use roger_state::{AppState, DeckCard, DeckCardKind, PlanStage};

pub struct RenderCtx<'a> {
    pub state: &'a AppState,
    pub tokens: &'a ResolvedTokens,
    pub viewport: Size,
    pub time_sec: f32,
    pub ui: &'a Interaction,
    pub focused_test_id: Option<&'a str>,
    pub hovered_test_id: Option<&'a str>,
    pub hot_reload_generation: u64,
    pub(crate) precomputed_dock: Option<&'a roger_state::features::dock::DockThreads<'a>>,
    pub(crate) cached_deck_cards: std::cell::OnceCell<Vec<DeckCard>>,
}

impl<'a> RenderCtx<'a> {
    pub fn deck_cards(&self) -> &[DeckCard] {
        if let Some(threads) = self.precomputed_dock {
            return &threads.cards;
        }
        self.cached_deck_cards
            .get_or_init(|| self.state.deck_cards())
            .as_slice()
    }
    pub fn is_focused(&self, test_id: &str) -> bool {
        self.focused_test_id == Some(test_id)
    }

    pub fn is_hovered(&self, test_id: &str) -> bool {
        self.hovered_test_id == Some(test_id)
    }

    pub fn is_pressed(&self, test_id: &str) -> bool {
        self.ui.is_pressed(test_id)
    }

    pub fn wall_time_sec(&self) -> f32 {
        let t = self.ui.motion.now() as f32;
        if t > 0.0 { t } else { self.time_sec }
    }

    pub fn rotated_icon(
        &self,
        key: impl Into<String>,
        icon: IconKind,
        color: Color,
        size: f32,
        target_rotation: f32,
        ms: u32,
    ) -> Element {
        let key = key.into();
        let angle = self.ui.motion.value(&key, target_rotation);
        Element::icon(icon, color, size)
            .with_rotation(angle)
            .with_motion(key, target_rotation, target_rotation, ms, Ease::Out)
    }
}

pub fn build_main_view(ctx: &RenderCtx<'_>) -> Element {
    let issues = ctx
        .state
        .features
        .linear
        .workspace
        .as_ref()
        .filter(|ws| !ws.url_key.is_empty() && !ws.team_keys.is_empty())
        .map(|ws| (ws.url_key.as_str(), ws.team_keys.as_slice()));
    let marks = crate::features::status_chips::status_marks(ctx);
    roger_kit::rich::with_markdown_defaults(issues, Some(&marks), || build_main_view_inner(ctx))
}

fn build_main_view_inner(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let inspector_shown = ctx
        .state
        .inspector_open()
        .then(|| ctx.ui.motion.value("inspector-open", 0.0));
    let inspector_opaque = inspector_shown.is_some_and(|shown| shown >= 0.999);

    let mut root = Element::column(Role::Window)
        .with_test_id("roger-window")
        .with_label("Roger")
        .with_style(LayoutStyle::column().w_full().h_full().clip())
        .with_background(if inspector_opaque {
            tokens.bg_chat
        } else {
            tokens.bg_sidebar
        });

    if !inspector_opaque {
        let dock_threads = ctx.state.dock_threads();
        let ws_ctx = RenderCtx {
            state: ctx.state,
            tokens: ctx.tokens,
            viewport: ctx.viewport,
            time_sec: ctx.time_sec,
            ui: ctx.ui,
            focused_test_id: ctx.focused_test_id,
            hovered_test_id: ctx.hovered_test_id,
            hot_reload_generation: ctx.hot_reload_generation,
            precomputed_dock: Some(&dock_threads),
            cached_deck_cards: std::cell::OnceCell::new(),
        };
        root = root
            .child(build_titlebar(&ws_ctx))
            .children(crate::features::shell::connection_banners(&ws_ctx))
            .child(build_workspace_frame(&ws_ctx));
    }

    if let Some(shown) = inspector_shown {
        let mut inspector = crate::features::inspector::build(ctx);
        let thread = ctx.state.inspector_task_id.as_deref().unwrap_or("");
        crate::features::status_chips::chip_references(ctx, thread, &mut inspector, false);
        root = root.child(
            inspector
                .with_motion("inspector-open", 0.0, 1.0, 100, Ease::Out)
                .with_effects(shown, 0.0, 0.0),
        );
    }

    root = root.children(crate::features::setup::build_setup_modal(ctx));
    root = root.children(crate::features::settings::build_settings_modal(ctx));
    root = root.children(crate::features::shell::project_modal(ctx));
    root = root.children(crate::features::shell::search_palette(ctx));
    root = root.children(crate::features::shell::lightbox(ctx));

    root = root.children(crate::features::shell::toast_stack(ctx));
    root = root.children(crate::features::chats::selection_toolbar(ctx));
    root = root.children(crate::features::status_chips::inline_preview(ctx));

    root.children(tooltip_layer(ctx.ui, tokens))
}

fn build_titlebar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let brand_icon = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .p(1.0)
                .margin(Edges::all(-1.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(6.0)
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 20.0));

    let mut brand = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(7.0).shrink(0.0))
        .child(brand_icon);
    if ctx.viewport.width > 680.0 {
        brand = brand.child(
            Element::text(
                "Roger",
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.5,
                    weight: FontWeight::Bold,
                    line_height: 1.45,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(-0.02),
        );
    }

    Element::row(Role::Region)
        .with_test_id("titlebar")
        .with_label("Titlebar")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 88.0))
                .align(Align::Center)
                .justify(Justify::Start)
                .gap(7.0)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(brand)
}

fn is_quiet_light_orbit(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.canvas_mode == CanvasMode::Orbit25
        && ctx.state.canvas_style == CanvasStyle::Orbit25Light
}

fn is_dock_expanded(ctx: &RenderCtx<'_>) -> bool {
    let has_recent = match ctx.precomputed_dock {
        Some(threads) => threads.selection.visible_count > 0,
        None => ctx.state.dock_threads().selection.visible_count > 0,
    };
    let expanded = if is_quiet_light_orbit(ctx) {
        !ctx.state.threads_dock_expanded || ctx.state.threads_dock_view != ThreadsDockView::Recent
    } else {
        ctx.state.threads_dock_expanded
    };
    expanded && (has_recent || ctx.state.threads_dock_view != ThreadsDockView::Recent)
}

fn build_workspace_frame(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dock_expanded = is_dock_expanded(ctx);
    let plain = ctx.state.prefs.plain_view;

    let glow_tint = Color::from_rgba8(94, 106, 210, 255);
    let top_glow = Element::radial_glow(0.5, -0.12, 602.0, 266.0, glow_tint.with_alpha(0.08))
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    let bottom_glow = Element::radial_glow(0.5, 1.08, 434.0, 210.0, glow_tint.with_alpha(0.05))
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
        .with_radius(8.0)
        .children((!plain).then_some(top_glow))
        .children((!plain).then_some(bottom_glow));

    match ctx.state.canvas_mode {
        _ if ctx.state.first_load().is_some() => {
            frame = frame.children(crate::features::shell::first_load(ctx));
        }
        CanvasMode::Orbit25 => {
            let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
            let orbit_dark = tokens.theme == ThemeMode::Dark;
            let stage_bounds = Rect::new(
                0.0,
                0.0,
                (ctx.viewport.width - 12.0).max(320.0),
                (ctx.viewport.height - 50.0 - crate::features::shell::banners_height(ctx)).max(240.0),
            );
            if !plain {
                let orbit_data = build_orbit_scene_data(ctx, false, is_quiet_light);
                let mut orbit_canvas = Element::orbit25_with_scene(
                    ctx.time_sec,
                    ctx.state.running_orbit_count() as u32,
                    orbit_dark,
                    tokens.accent_color,
                    orbit_data.params.clone(),
                )
                .with_test_id("orbit-ambient")
                .with_label("Orbit 2.5D")
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                )));
                orbit_canvas = with_orbit_motions(ctx, orbit_canvas, &orbit_data.motions)
                    .draggable(ORBIT_TURN)
                    .with_cursor(CursorKind::Grab);
                if ctx.state.orbit_focused_planet.is_some() {
                    orbit_canvas = orbit_canvas.with_action(UiAction::FocusOrbitPlanet(None));
                }
                frame = frame
                    .child(orbit_canvas)
                    .child(build_orbit_interactive_layer(
                        ctx,
                        stage_bounds,
                        &orbit_data,
                    ));
            }
            frame = frame.child(build_orbit_toolbar(ctx));
            if let Some(strip) = build_orbit_card_strip(ctx) {
                frame = frame.child(strip);
            }
        }
        CanvasMode::Cards => {
            let orbit_style = matches!(
                ctx.state.canvas_style,
                CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
            );
            if orbit_style && !plain {
                let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
                let orbit_dark = tokens.theme == ThemeMode::Dark;
                let stage_bounds = Rect::new(
                    0.0,
                    0.0,
                    (ctx.viewport.width - 12.0).max(320.0),
                    (ctx.viewport.height - 50.0 - crate::features::shell::banners_height(ctx))
                        .max(240.0),
                );
                let orbit_data = build_orbit_scene_data(ctx, true, is_quiet_light);
                let mut orbit_canvas = Element::orbit25_with_scene(
                    ctx.time_sec,
                    ctx.state.running_orbit_count() as u32,
                    orbit_dark,
                    tokens.accent_color,
                    orbit_data.params.clone(),
                )
                .with_test_id("orbit-ambient")
                .with_label("Orbit 2.5D")
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                )));
                orbit_canvas = with_orbit_motions(ctx, orbit_canvas, &orbit_data.motions);
                frame = frame
                    .child(orbit_canvas)
                    .child(build_orbit_planet_labels(ctx, stage_bounds, &orbit_data));
            }
            frame = frame.child(build_card_deck_stage(ctx));
        }
    }

    if dock_expanded {
        frame = frame.child(crate::features::dock::dock(ctx));
    } else {
        frame = frame.child(crate::features::dock::collapsed(ctx));
    }

    frame = frame
        .child(build_launcher_bar(ctx))
        .child(build_bottom_left_controls(ctx));

    frame = frame.children(crate::features::linear::elements(ctx));

    frame = frame.children(crate::features::dock::readout(ctx));

    if ctx.state.canvas_mode == CanvasMode::Orbit25 {
        frame = frame.children(build_orbit_style_popover(ctx));
    }

    if ctx.state.repos_popover_open {
        frame = frame.child(crate::overlays::build_indexed_repos_popover(ctx));
    }

    frame
}

// why: nothing accepts this payload, so letting go of a drag can never act on anything.
const ORBIT_TURN: &str = "orbit-turn";
const ORBIT_STYLE_POPOVER: &str = "orbit-style-menu";

fn build_orbit_style_popover(ctx: &RenderCtx<'_>) -> Option<Element> {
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

fn build_orbit_toolbar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let is_quiet_light = is_quiet_light_orbit(ctx);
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
                .shrink(0.0),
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
        .child(label(repos_label, 11.0, FontWeight::Medium, repos_fg))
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

    let right_group = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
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
                Color::rgba(0.851, 0.608, 0.322, 0.42),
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
                    .shrink(0.0),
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
                .child(label("Roger dispatching…", 11.0, FontWeight::Medium, text_col));
        } else if running > 0 {
            let dot_alpha = if ctx.ui.motion.reduced {
                1.0
            } else {
                0.675 + 0.325 * (ctx.wall_time_sec() * std::f32::consts::TAU / 1.8).cos()
            };
            status_pill = status_pill
                .child(dot_el(tokens.success, 6.0).with_effects(dot_alpha, 0.0, 0.0))
                .child(label(
                    format!("{running} active · 2.5D Orbit"),
                    11.0,
                    FontWeight::Medium,
                    text_col,
                ));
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
                .child(label(
                    "Roger standing by · 2.5D Orbit",
                    11.0,
                    FontWeight::Medium,
                    text_col,
                ));
        }
        bar = bar.child(status_pill);
    } else {
        bar = bar.child(spacer());
    }

    bar.child(right_group)
}

fn build_orbit_card_strip(ctx: &RenderCtx<'_>) -> Option<Element> {
    let cards = ctx.deck_cards();
    if cards.is_empty() {
        return None;
    }
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let strip_top = if stage_w < 1480.0 { 54.0 } else { 12.0 };
    let strip = build_card_strip(ctx, cards, is_quiet_light_orbit(ctx));
    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::new(
                        Some(strip_top),
                        Some(16.0),
                        None,
                        Some(16.0),
                    ))
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .child(strip),
    )
}

struct OrbitBotMeta {
    task_id: String,
    title: String,
    bot_name: &'static str,
    status_label: String,
}

struct OrbitPlanetMeta {
    name: String,
    thread_count: usize,
}

struct OrbitMotionEntry {
    key: String,
    from: f32,
    target: f32,
    ms: u32,
    ease: Ease,
}

struct OrbitSceneData {
    params: OrbitSceneParams,
    planets: Vec<OrbitPlanetMeta>,
    bots: Vec<OrbitBotMeta>,
    motions: Vec<OrbitMotionEntry>,
}

const MAX_DEV_ERROR_CHARS: usize = 90;

fn reply_card(cards: &[DeckCard]) -> Option<usize> {
    cards
        .iter()
        .position(|card| card.kind == DeckCardKind::Reply)
}

fn effect_key(seq: u32) -> String {
    format!("orbit-fx-{seq}")
}

fn orbit_progress(ctx: &RenderCtx<'_>, seq: u32) -> u16 {
    (ctx.ui.motion.value(&effect_key(seq), 0.0) * 1000.0) as u16
}

fn with_orbit_motions(
    ctx: &RenderCtx<'_>,
    mut canvas: Element,
    motions: &[OrbitMotionEntry],
) -> Element {
    let events = &ctx.state.features.canvas.orbit_events;
    let timed = events
        .arrived
        .iter()
        .map(|event| (event.seq, ARRIVAL_MS))
        .chain(events.merged.iter().map(|event| (event.seq, DEPARTURE_MS)))
        .chain(events.moved.iter().map(|event| (event.seq, FLIGHT_MS)))
        .chain(events.nod.map(|seq| (seq, NOD_MS)));
    for (seq, ms) in timed {
        canvas = canvas.with_motion(effect_key(seq), 0.0, 1.0, ms, Ease::Linear);
    }
    for m in motions {
        canvas = canvas.with_motion(m.key.clone(), m.from, m.target, m.ms, m.ease);
    }
    canvas
}

fn hovered_strip_task<'a>(ctx: &'a RenderCtx<'_>, cards: &'a [DeckCard]) -> Option<&'a str> {
    let idx = ctx
        .hovered_test_id?
        .strip_prefix("orbit-card-")?
        .parse::<usize>()
        .ok()?;
    let card = cards.get(idx)?;
    ctx.state
        .card_thread(card)
        .map(|t| t.id.as_str())
        .or_else(|| (!card.task_id.is_empty()).then_some(card.task_id.as_str()))
}

fn build_orbit_scene_data(
    ctx: &RenderCtx<'_>,
    is_card_open: bool,
    is_quiet_light: bool,
) -> OrbitSceneData {
    let cards = ctx.deck_cards();
    let world = ctx.state.orbit_world();
    let events = &ctx.state.features.canvas.orbit_events;
    let is_still = ctx.ui.motion.reduced;

    let hovered_planet = if is_card_open {
        None
    } else {
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-planet-"))
            .and_then(|s| s.parse::<usize>().ok())
    };
    let strip_hover = if is_card_open {
        None
    } else {
        hovered_strip_task(ctx, cards)
    };
    let hovered_bot_task = if is_card_open {
        None
    } else {
        let tabbed_to = ctx.ui.focus.focused_test_id.as_deref();
        let tabbed_to = tabbed_to.filter(|_| ctx.ui.shows_ring());
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-bot-"))
            .or(strip_hover)
            .or_else(|| ctx.ui.hovered_dock_task())
            .or_else(|| tabbed_to.and_then(|tid| tid.strip_prefix("task-row-")))
    };
    let focused_planet = if is_card_open {
        None
    } else {
        ctx.state
            .orbit_focused_planet
            .filter(|&fp| fp < world.planets.len())
    };

    let mut motions = Vec::with_capacity(world.planets.len() * 4 + world.bots.len() * 3);

    let mut planet_needs_you = vec![false; world.planets.len()];
    let mut planet_working = vec![0usize; world.planets.len()];
    let mut hovered_bot_planet: Option<usize> = None;
    for b in &world.bots {
        if let Some(p_idx) = b.planet_idx {
            if b.sign.is_some() {
                planet_needs_you[p_idx] = true;
            }
            if b.pose == OrbitPose::Orbit {
                planet_working[p_idx] += 1;
            }
            if hovered_bot_task == Some(b.task_id.as_str()) {
                hovered_bot_planet = Some(p_idx);
            }
        }
    }

    let mut planet_inputs = Vec::with_capacity(world.planets.len());
    let mut planet_meta = Vec::with_capacity(world.planets.len());
    for (i, p) in world.planets.iter().enumerate() {
        let is_focused = focused_planet == Some(i);
        let is_hot = is_focused || hovered_planet == Some(i) || hovered_bot_planet == Some(i);
        let target_focus = if is_focused { 1.0 } else { 0.0 };
        let target_hot = if is_hot { 1.0 } else { 0.0 };
        let target_dim = if let Some(fp) = focused_planet {
            if fp == i { 0.0 } else { 1.0 }
        } else if is_quiet_light && !is_hot && !planet_needs_you[i] {
            QUIET_REST
        } else {
            0.0
        };
        let target_activity = (planet_working[i] as f32 * 0.5).min(1.0);

        let fk = format!("orbit-pf-{}", p.id);
        let hk = format!("orbit-ph-{}", p.id);
        let dk = format!("orbit-pd-{}", p.id);
        let ak = format!("orbit-pa-{}", p.id);
        let focus_t = ctx.ui.motion.value(&fk, target_focus);
        let hot_t = ctx.ui.motion.value(&hk, target_hot);
        let dim_t = ctx.ui.motion.value(&dk, target_dim);
        let activity_t = ctx.ui.motion.value(&ak, target_activity);
        motions.push(OrbitMotionEntry {
            key: fk,
            from: target_focus,
            target: target_focus,
            ms: 500,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: hk,
            from: target_hot,
            target: target_hot,
            ms: 240,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: dk,
            from: target_dim,
            target: target_dim,
            ms: 500,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: ak,
            from: target_activity,
            target: target_activity,
            ms: 500,
            ease: Ease::Out,
        });

        planet_inputs.push(OrbitPlanetInput {
            style: p.style,
            ring: p.ring,
            base_angle: p.angle,
            base_scale: p.scale,
            focus_t,
            hot_t,
            dim_t,
            activity_t,
        });
        planet_meta.push(OrbitPlanetMeta {
            name: p.name.clone(),
            thread_count: p.thread_count,
        });
    }

    let planet_index_by_id: std::collections::HashMap<&str, usize> = world
        .planets
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();

    let host_buckets = world.planets.len() + 1;
    let mut orbit_totals = vec![0usize; host_buckets];
    for b in &world.bots {
        if b.pose == OrbitPose::Orbit {
            let bucket = b.planet_idx.unwrap_or(world.planets.len());
            orbit_totals[bucket] += 1;
        }
    }
    let mut orbit_seen = vec![0usize; host_buckets];
    let mut pose_slots = vec![[0usize; 3]; host_buckets];

    let active_deck_task_id = if is_card_open && !cards.is_empty() {
        let idx = ctx.state.selected_deck_index.min(cards.len() - 1);
        let card = &cards[idx];
        ctx.state
            .card_thread(card)
            .map(|t| t.id.as_str())
            .or_else(|| (!card.task_id.is_empty()).then_some(card.task_id.as_str()))
    } else {
        None
    };

    let mut bots = Vec::with_capacity(world.bots.len() + events.merged.len());
    let mut bot_meta = Vec::with_capacity(world.bots.len() + events.merged.len());

    for b in &world.bots {
        let bucket = b.planet_idx.unwrap_or(world.planets.len());
        let pose_i = match b.pose {
            OrbitPose::Orbit => 0,
            OrbitPose::Park => 1,
            OrbitPose::Stand => 2,
        };
        let raw_slot = pose_slots[bucket][pose_i];
        pose_slots[bucket][pose_i] += 1;

        let lap_offset = if b.pose == OrbitPose::Orbit {
            let crew_i = orbit_seen[bucket];
            orbit_seen[bucket] += 1;
            let total_crew = orbit_totals[bucket].max(1);
            let target_lap = if is_still {
                (crew_i as f32 + 0.5) / (total_crew as f32 + 0.5) * std::f32::consts::PI
            } else {
                (crew_i as f32 / total_crew as f32) * std::f32::consts::TAU
            };
            let lk = format!("orbit-lap-{}", b.task_id);
            let cur = ctx.ui.motion.value(&lk, target_lap);
            motions.push(OrbitMotionEntry {
                key: lk,
                from: target_lap,
                target: target_lap,
                ms: 1200,
                ease: Ease::Out,
            });
            Some(cur)
        } else {
            None
        };

        let slot_override = if b.pose != OrbitPose::Orbit {
            let sk = format!("orbit-slot-{}", b.task_id);
            let target_slot = raw_slot as f32;
            let cur = ctx.ui.motion.value(&sk, target_slot);
            motions.push(OrbitMotionEntry {
                key: sk,
                from: target_slot,
                target: target_slot,
                ms: 450,
                ease: Ease::Out,
            });
            Some(cur)
        } else {
            Some(raw_slot as f32)
        };

        let arriving = events.arrived.iter().find(|e| e.task_id == b.task_id);
        let moving = events.moved.iter().find(|e| e.task_id == b.task_id);
        let effect = if let Some(ev) = arriving.filter(|_| b.pose == OrbitPose::Orbit) {
            let p = orbit_progress(ctx, ev.seq);
            if p < 1000 && !is_still {
                OrbitBotEffect::Arriving(p)
            } else {
                OrbitBotEffect::None
            }
        } else if let Some(mv) = moving {
            let p = orbit_progress(ctx, mv.seq);
            if p < 1000 && !is_still {
                let from_planet = mv
                    .from_planet_id
                    .as_deref()
                    .and_then(|id| planet_index_by_id.get(id).copied());
                OrbitBotEffect::Flying {
                    from_planet,
                    from_pose: mv.from_pose,
                    from_slot: mv.from_slot,
                    from_lap: mv.from_lap,
                    permille: p,
                }
            } else {
                OrbitBotEffect::None
            }
        } else {
            OrbitBotEffect::None
        };

        let hovered = hovered_bot_task == Some(b.task_id.as_str());
        let selected = is_card_open && active_deck_task_id == Some(b.task_id.as_str());
        let target_hot = if hovered || selected { 1.0 } else { 0.0 };
        let bhk = format!("orbit-bh-{}", b.task_id);
        let hot_t = ctx.ui.motion.value(&bhk, target_hot);
        motions.push(OrbitMotionEntry {
            key: bhk,
            from: target_hot,
            target: target_hot,
            ms: 200,
            ease: Ease::Out,
        });

        let settled = matches!(effect, OrbitBotEffect::None);
        let tucked = is_quiet_light
            && b.mood != OrbitMood::Awake
            && settled
            && !hovered
            && !selected
            && (focused_planet.is_none() || b.planet_idx != focused_planet);

        bots.push(OrbitBotInput {
            bot_idx: b.bot_idx,
            palette_idx: b.palette_idx,
            planet_idx: b.planet_idx.unwrap_or(0),
            host_is_roger: b.planet_idx.is_none(),
            pose: b.pose,
            mood: b.mood,
            sign: b.sign,
            hovered,
            selected,
            hot_t,
            lap_offset,
            slot_override,
            phase: Some(b.phase),
            tucked,
            effect,
        });
        bot_meta.push(OrbitBotMeta {
            task_id: b.task_id.clone(),
            title: b.title.clone(),
            bot_name: b.bot_name,
            status_label: b.status_label.clone(),
        });
    }

    for event in &events.merged {
        let progress = orbit_progress(ctx, event.seq);
        if progress >= 1000 || is_still {
            continue;
        }
        let Some(task) = ctx
            .state
            .history_tasks
            .iter()
            .find(|t| t.id == event.task_id)
        else {
            continue;
        };
        let p_idx = task
            .project_id
            .as_deref()
            .and_then(|id| planet_index_by_id.get(id).copied());
        let id = roger_state::logic::threads::crew::resolve_crew_identities(
            &[task.id.as_str()],
            &std::collections::HashMap::new(),
        )[&task.id];
        bots.push(OrbitBotInput {
            bot_idx: id.bot as u8,
            palette_idx: id.palette as u8,
            planet_idx: p_idx.unwrap_or(0),
            host_is_roger: p_idx.is_none(),
            pose: event.pose,
            mood: OrbitMood::Awake,
            sign: None,
            hovered: false,
            selected: false,
            hot_t: 0.0,
            lap_offset: Some(event.lap_offset),
            slot_override: Some(event.slot as f32),
            phase: None,
            tucked: false,
            effect: OrbitBotEffect::Leaving(progress),
        });
        bot_meta.push(OrbitBotMeta {
            task_id: task.id.clone(),
            title: task.title.clone(),
            bot_name: id.bot.name(),
            status_label: "Completed".to_string(),
        });
    }

    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let narrow_overlay = stage_w < 940.0;
    let dock_open = is_dock_expanded(ctx);
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let right_dock_w: f32 = if dock_open && !narrow_overlay {
        if elevated_dock || crate::features::slack::is_open(ctx) {
            308.0
        } else {
            264.0
        }
    } else {
        0.0
    };
    let linear_w: f32 = if crate::features::linear::pane_shown(ctx) && !narrow_overlay {
        264.0
    } else {
        0.0
    };
    let max_side = right_dock_w.max(linear_w);
    let side_inset = if max_side > 0.0 { max_side + 32.0 } else { 0.0 };
    let lifted_chrome = stage_w < 1104.0;

    let params = OrbitSceneParams {
        side_inset,
        lifted_chrome,
        focused_planet,
        hovered_planet,
        planets: Some(planet_inputs),
        bots,
        is_card_open,
        is_quiet_light,
        planet_count: world.planets.len(),
        is_still,
        turn: ctx.state.features.canvas.orbit_turn,
        parallax: ctx.state.features.canvas.orbit_parallax,
        has_reply: reply_card(cards).is_some(),
        forging: ctx.state.is_roger_replying(),
        nod: events.nod.map_or(0, |seq| orbit_progress(ctx, seq)),
        beat_tick: if ctx.state.now_ms > 0 {
            ((ctx.state.now_ms / i64::from(roger_core::ROBOT_TICK_MS)) as u32).max(1)
        } else {
            0
        },
        flare: 0.0,
    };
    OrbitSceneData {
        params,
        planets: planet_meta,
        bots: bot_meta,
        motions,
    }
}

fn shadowed_orbit_text(text: String, style: TextStyle, shadow_color: Color) -> Element {
    let mut cmds = Vec::with_capacity(9);
    let passes: [(f32, f32, f32); 9] = [
        (-2.0, 0.0, 0.34),
        (2.0, 0.0, 0.34),
        (0.0, -2.0, 0.34),
        (0.0, 2.0, 0.42),
        (-1.0, -1.0, 0.65),
        (1.0, -1.0, 0.65),
        (-1.0, 1.0, 0.72),
        (1.0, 1.0, 0.72),
        (0.0, 1.0, 0.85),
    ];
    for (dx, dy, alpha) in passes {
        let mut s = style.clone();
        s.color = shadow_color.with_alpha(alpha);
        cmds.push(PaintCommand::Text {
            bounds: Rect::new(dx, dy, 240.0, 22.0),
            text: text.clone(),
            style: s,
        });
    }
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(
            Element::drawing(cmds)
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
        .child(Element::text(text, style))
}

fn orbit_planet_label_row(
    ctx: &RenderCtx<'_>,
    idx: usize,
    p: &roger_core::OrbitPlanetGeom,
    name: &str,
    count: usize,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let name_key = format!("orbit-pn-{idx}");
    let target_op = if p.dim > 0.5 { 0.0 } else { 1.0 };
    let name_op = ctx.ui.motion.value(&name_key, target_op);
    if name_op <= 0.01 && target_op <= 0.01 {
        return None;
    }
    let hit_size = (p.radius_px * 2.0 + 8.0).max(28.0).round();
    let label_w = 240.0;
    let lx = p.x - label_w * 0.5;
    let ly = p.y + hit_size * 0.5;
    let name_style = TextStyle {
        font: FontKind::Sans,
        size: 11.0,
        weight: FontWeight::SemiBold,
        line_height: 1.35,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: false,
    };
    let count_style = TextStyle {
        font: FontKind::Mono,
        size: 11.0,
        weight: FontWeight::Medium,
        line_height: 1.35,
        color: tokens.text_secondary,
        align: TextAlign::Left,
        wrap: false,
    };
    let name_el = shadowed_orbit_text(name.to_string(), name_style, tokens.bg_chat);
    let count_el = shadowed_orbit_text(format!("{count}"), count_style, tokens.bg_chat);
    let content = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .py(2.0)
                .align(Align::Center)
                .gap(5.0)
                .shrink(0.0),
        )
        .child(name_el)
        .child(count_el);
    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .absolute(Rect::new(lx, ly, label_w, 22.0))
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_motion(name_key, target_op, target_op, 100, Ease::Out)
            .with_effects(name_op, 0.0, 0.0)
            .child(content),
    )
}

fn build_orbit_planet_labels(
    ctx: &RenderCtx<'_>,
    stage_bounds: Rect,
    data: &OrbitSceneData,
) -> Element {
    let scene = compute_orbit_scene(stage_bounds, ctx.time_sec, &data.params);
    let mut layer = Element::container(Role::Region)
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));
    for (i, p) in scene.planets.iter().enumerate() {
        let (name, count) = data
            .planets
            .get(i)
            .map(|pm| (pm.name.as_str(), pm.thread_count))
            .unwrap_or(("Workspace", 0));
        if let Some(name_row) = orbit_planet_label_row(ctx, i, p, name, count) {
            layer = layer.child(name_row);
        }
    }
    layer
}

fn build_orbit_interactive_layer(
    ctx: &RenderCtx<'_>,
    stage_bounds: Rect,
    data: &OrbitSceneData,
) -> Element {
    let tokens = ctx.tokens;
    let params = &data.params;
    let scene = compute_orbit_scene(stage_bounds, ctx.time_sec, params);

    let any_overlay_open = ctx.state.settings_open
        || ctx.state.setup_open
        || ctx.state.inspector_open()
        || ctx.state.repos_popover_open
        || ctx.state.repo_popover_open
        || ctx.state.action_in_repo_menu_open
        || ctx.state.audit_target_repo_menu_open
        || ctx.state.perf_popover_open
        || ctx.ui.popovers.has_open();
    let show_hover_tip = !ctx
        .hovered_test_id
        .is_some_and(|tid| tid.starts_with("orbit-card-"));

    let mut layer = Element::container(Role::Region)
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    for (i, p) in scene.planets.iter().enumerate() {
        let hit_size = (p.radius_px * 2.0 + 8.0).max(28.0).round();
        let hx = (p.x - hit_size * 0.5).clamp(4.0, (stage_bounds.width - hit_size - 4.0).max(4.0));
        let hy = (p.y - hit_size * 0.5).clamp(4.0, (stage_bounds.height - hit_size - 4.0).max(4.0));
        let (name, count) = data
            .planets
            .get(i)
            .map(|pm| (pm.name.as_str(), pm.thread_count))
            .unwrap_or(("Workspace", 0));
        let thread_word = if count == 1 { "thread" } else { "threads" };
        let planet_tid = format!("orbit-planet-{i}");

        let planet_hit = Element::container(Role::Button)
            .with_test_id(planet_tid)
            .with_label(format!("{name}, {count} {thread_word}"))
            .with_selected(p.focused)
            .with_action(UiAction::FocusOrbitPlanet(Some(i)))
            .draggable(ORBIT_TURN)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(hx, hy, hit_size, hit_size)));
        layer = layer.child(planet_hit);

        if let Some(name_row) = orbit_planet_label_row(ctx, i, p, name, count) {
            layer = layer.child(name_row);
        }
    }

    if let Some(index) = reply_card(ctx.deck_cards()).filter(|_| params.has_reply) {
        let size = (84.0 * scene.stage.unit).max(28.0);
        let (x, y) = (scene.stage.center_x, scene.stage.center_y);
        let roger = Element::container(Role::Button)
            .with_test_id("orbit-roger")
            .with_label("Roger replied. Open the reply")
            .with_action(CardsAction::OpenDeckCard(index).into())
            .draggable(ORBIT_TURN)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(
                x - size * 0.5,
                y - size * 0.5,
                size,
                size,
            )));
        layer = layer.child(roger);
    }

    let mut hovered_tooltip: Option<Element> = None;

    for b in &scene.bots {
        if b.tucked {
            continue;
        }
        let flying_home = matches!(params.bots[b.input_idx].effect, OrbitBotEffect::Leaving(_));
        let Some(meta) = data.bots.get(b.input_idx).filter(|_| !flying_home) else {
            continue;
        };
        let bot_tid = format!("orbit-bot-{}", meta.task_id);
        let hit = b.hit_size;
        let bx = (b.x - hit * 0.5).clamp(4.0, (stage_bounds.width - hit - 4.0).max(4.0));
        let by = (b.y - hit * 0.5).clamp(4.0, (stage_bounds.height - hit - 4.0).max(4.0));

        let bot_hit = Element::container(Role::Button)
            .with_test_id(bot_tid.clone())
            .draggable(ORBIT_TURN)
            .on_shift_click(roger_core::DockAction::Attach(meta.task_id.clone()).into())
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

        if b.hovered && show_hover_tip && !any_overlay_open {
            let subtitle = format!("{} · {}", meta.bot_name, meta.status_label);
            let tip_bg = tokens.glass_pill_bg;
            let tip = Element::column(Role::Tooltip)
                .with_test_id("orbit-bot-tooltip")
                .with_label(meta.title.clone())
                .with_layer(roger_layout::LayerSpec {
                    kind: roger_core::LayerKind::Tooltip,
                    anchor: Some(roger_core::Anchor::Node(bot_tid)),
                    placement: roger_layout::Placement {
                        side: roger_layout::Side::Bottom,
                        align: Align::Center,
                        offset: 8.0,
                    },
                    dismiss: None,
                    takes_focus: false,
                    autofocus: None,
                    inert: true,
                })
                .with_style(
                    LayoutStyle::column()
                        .max_w(230.0)
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(2.0),
                )
                .with_background(tip_bg)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(8.0)
                .with_shadow(Shadow {
                    offset_x: 0.0,
                    offset_y: 10.0,
                    blur: 28.0,
                    spread: 0.0,
                    color: tokens.shadow_pop,
                })
                .child(Element::text(
                    meta.title.clone(),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.35,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ))
                .child(label(
                    subtitle,
                    11.0,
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
        let whole_bg = if hovered {
            match tokens.theme {
                ThemeMode::Dark => Color::rgba(30.0 / 255.0, 32.0 / 255.0, 38.0 / 255.0, 0.96),
                ThemeMode::Light => Color::rgba(244.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0, 0.98),
            }
        } else {
            tokens.glass_pill_bg
        };
        let whole_fg = if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let whole_btn = Element::row(Role::Button)
            .with_test_id("orbit-whole-system")
            .with_label("Whole system")
            .with_action(UiAction::FocusOrbitPlanet(None))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::tl(50.0, 18.0))
                    .h(28.0)
                    .px(11.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(whole_bg)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(999.0)
            .child(Element::icon(IconKind::Minimize2, whole_fg, 11.0))
            .child(label("Whole system", 11.0, FontWeight::Medium, whole_fg));
        layer = layer.child(whole_btn);
    }

    layer
}

fn build_card_deck_stage(ctx: &RenderCtx<'_>) -> Element {
    let cards = ctx.deck_cards();
    let active_idx = if cards.is_empty() {
        0
    } else {
        ctx.state.selected_deck_index.min(cards.len() - 1)
    };
    let active_card = cards.get(active_idx);
    let (wide, compare_wide) = active_card.map_or((false, false), |card| card_widths(ctx, card));
    let (left_inset, right_inset, canvas_w) = deck_insets(ctx, compare_wide);
    let target_width = deck_max_width(ctx, wide, compare_wide);
    let animated_width = ctx.ui.motion.value("deck-shell-width", target_width);
    let mut deck_shell_style = LayoutStyle::column()
        .w_full()
        .max_w(animated_width)
        .gap(10.0)
        .min_h(0.0);
    deck_shell_style.max_height = Dim::Percent(100.0);

    let deck_shell = Element::column(Role::Region)
        .with_style(deck_shell_style)
        .with_motion("deck-shell-width", target_width, target_width, 180, Ease::Out)
        .child(build_deck_nav(ctx, cards, active_idx))
        .child({
            let mut card = build_deck_card(ctx, active_card, active_idx, cards.len());
            let thread = active_card.map_or("", |card| card.task_id.as_str());
            crate::features::status_chips::chip_references(ctx, thread, &mut card, false);
            card
        })
        .children(crate::features::shell::deck_toasts(ctx));

    let anim_left = ctx.ui.motion.value("deck-stage-pad-left", left_inset);
    let anim_right = ctx.ui.motion.value("deck-stage-pad-right", right_inset);
    let padding = if deck_is_over_orbit(ctx) {
        let lift = if compute_threads_dock_layout(canvas_w).lift_pill_above_launcher {
            40.0
        } else {
            0.0
        };
        Edges::new(18.0, anim_right, 20.0 + lift, anim_left)
    } else {
        // why: the original pads the bottom by the left inset here, which sets the card's height.
        Edges::new(18.0, anim_right, anim_left, anim_right)
    };
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(padding)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .with_motion("deck-stage-pad-left", left_inset, left_inset, 180, Ease::Out)
        .with_motion("deck-stage-pad-right", right_inset, right_inset, 180, Ease::Out)
        .child(deck_shell)
}

fn deck_insets(ctx: &RenderCtx<'_>, compare_wide: bool) -> (f32, f32, f32) {
    let canvas_w = (ctx.viewport.width - 12.0).max(320.0);
    let dock_open = is_dock_expanded(ctx);
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let dock_w: f32 = if dock_open {
        if elevated_dock {
            308.0
        } else {
            264.0
        }
    } else {
        0.0
    };
    let slack_w = if crate::features::slack::is_inline_open(ctx) {
        roger_state::logic::threads::threads_hud::SLACK_PANEL_WIDTH
    } else {
        0.0
    };
    let right_dock_w = dock_w.max(slack_w);
    let left_dock_w = if crate::features::linear::pane_inline(ctx) {
        264.0
    } else {
        0.0
    };
    let dock_clearance = |w: f32| -> f32 {
        if w <= 0.0 {
            20.0
        } else {
            (w.ceil() + 32.0).max(20.0)
        }
    };
    let right_clear = dock_clearance(right_dock_w);
    let left_clear = dock_clearance(left_dock_w);
    let card_max_w = if compare_wide { 1240.0 } else { 680.0 };
    let mirror = |side: f32, other: f32| -> f32 {
        side.max(other.min((canvas_w - card_max_w - other).floor()))
    };
    let right_inset = mirror(right_clear, left_clear);
    let left_inset = mirror(left_clear, right_inset);
    (left_inset, right_inset, canvas_w)
}

pub(crate) fn deck_card_inner_width(
    ctx: &RenderCtx<'_>,
    wide: bool,
    compare_wide: bool,
) -> f32 {
    let (left_inset, right_inset, canvas_w) = deck_insets(ctx, compare_wide);
    let max_w = deck_max_width(ctx, wide, compare_wide);
    let card_w = (canvas_w - left_inset - right_inset).max(280.0).min(max_w);
    (card_w - 46.0).max(220.0)
}

fn card_widths(ctx: &RenderCtx<'_>, card: &DeckCard) -> (bool, bool) {
    let Some(decision_id) = card.decision_id.as_deref() else {
        return (false, false);
    };
    match card.kind {
        DeckCardKind::Results => {
            let decision = ctx.state.decision_by_id(decision_id);
            let compared = decision.and_then(|decision| ctx.state.compared_results(decision));
            (true, compared.is_some())
        }
        DeckCardKind::Plan => {
            let artifact = ctx.state.plan_artifact(decision_id, &card.task_id);
            let content = artifact.and_then(|artifact| artifact.content.as_deref());
            let documented = content.is_some_and(|content| !content.trim().is_empty());
            let reading = ctx.state.plan_step == 0
                && ctx.state.plan_reading(decision_id).comparing;
            (
                documented,
                plan_side_chat(ctx, card).is_some() || (documented && reading),
            )
        }
        _ => (false, false),
    }
}

fn deck_max_width(ctx: &RenderCtx<'_>, wide: bool, compare_wide: bool) -> f32 {
    if compare_wide {
        (ctx.viewport.width * 0.95).min(1240.0)
    } else if wide {
        (ctx.viewport.width * 0.94).min(920.0)
    } else {
        820.0
    }
}

fn plan_side_chat<'a>(ctx: &'a RenderCtx<'a>, card: &DeckCard) -> Option<&'a OrchPlanSideChat> {
    if card.kind != DeckCardKind::Plan {
        return None;
    }
    shown_side_chat(ctx, card.decision_id.as_deref()?)
}

fn build_deck_tab_pill(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    label_text: impl Into<String>,
    dot_color: Color,
    spinning: bool,
    selected: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let text = label_text.into();
    let (bg, border_color, fg) = if selected {
        (tokens.bg_surface, tokens.border_subtle, tokens.text_strong)
    } else if hovered {
        (tokens.bg_surface_hover, Color::TRANSPARENT, tokens.text_primary)
    } else {
        (Color::TRANSPARENT, Color::TRANSPARENT, tokens.text_muted)
    };

    let lead = if spinning {
        Element::icon(IconKind::Loader2, dot_color, 9.0)
    } else {
        dot_el(dot_color, 6.0)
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
        .with_border(Border::new(1.0, border_color))
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(lead)
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    el
}

fn deck_is_over_orbit(ctx: &RenderCtx<'_>) -> bool {
    matches!(
        ctx.state.canvas_style,
        CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
    )
}

fn build_deck_nav(ctx: &RenderCtx<'_>, cards: &[DeckCard], active_idx: usize) -> Element {
    let tokens = ctx.tokens;
    let pills_scroll = scroll_area(ctx.ui, "deck-pills", tokens);
    let mut pills = scroll_axis(pills_scroll, ScrollAxis::Horizontal);
    if !cards.is_empty() {
        pills = scroll_into_view(pills, format!("deck-tab-{active_idx}"));
    }
    let mut pills = pills
        .with_role(Role::TabList)
        .with_label("Pending cards")
        .arrow_navigation(true)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        );
    if let Some(scroll) = pills.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }

    for (idx, card) in cards.iter().enumerate() {
        let test_id = format!("deck-tab-{idx}");
        let CardNames { tab, name, tooltip, .. } = card_names(ctx.state, card);
        let spinning = card.kind == DeckCardKind::Chat && ctx.state.has_streaming_standalone_chat();
        pills = pills.child(
            build_deck_tab_pill(
                ctx,
                &test_id,
                tab,
                card_dot_color(card.kind, tokens),
                spinning,
                idx == active_idx,
                UiAction::SelectDeckIndex(idx),
            )
            .with_label(name)
            .with_tooltip(tooltip),
        );
    }

    let orbit_backdrop = deck_is_over_orbit(ctx);
    let mut header = Element::row(Role::Region)
        .with_test_id("deck-header")
        .with_label("Deck header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(2.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(10.0)
                .shrink(0.0),
        )
        .child(pills);
    if orbit_backdrop {
        let wash = tokens.bg_chat.with_alpha(0.86);
        header = header
            .with_background(wash)
            .with_radius(tokens.radius_md)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 0.0,
                spread: 4.0,
                color: wash,
            });
    }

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

        let mut arrows = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
            .child(counter_el)
            .child(
                deck_arrow_button(
                    "deck-prev",
                    "Previous card",
                    IconKind::ChevronLeft,
                    UiAction::PrevDeckCard,
                    active_idx == 0,
                    ctx,
                )
                .with_tooltip("Previous card (←)"),
            )
            .child(
                deck_arrow_button(
                    "deck-next",
                    "Next card",
                    IconKind::ChevronRight,
                    UiAction::NextDeckCard,
                    active_idx + 1 >= cards.len(),
                    ctx,
                )
                .with_tooltip("Next card (→)"),
            );
        if orbit_backdrop {
            arrows = arrows.child(
                deck_arrow_button(
                    "deck-put-away",
                    "Put cards away",
                    IconKind::X,
                    UiAction::SetCanvasMode(CanvasMode::Orbit25),
                    false,
                    ctx,
                )
                .with_tooltip("Put cards away (Esc)"),
            );
        }
        header = header.child(arrows);
    }

    header
}

fn deck_arrow_button(
    test_id: &str,
    accessible_label: &str,
    icon: IconKind,
    action: UiAction,
    disabled: bool,
    ctx: &RenderCtx<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(test_id);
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
        .with_focusable(true)
        .with_disabled(disabled)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .child(Element::icon(
            icon,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            13.0,
        ));

    if !disabled {
        el = el.with_action(action);
    }
    if disabled {
        el = el.with_effects(0.35, 0.0, 0.0);
    } else if hovered {
        el = el
            .with_background(tokens.bg_surface_hover)
            .with_border(Border::new(1.0, tokens.border_subtle));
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
        color: Color::rgba(0.0, 0.0, 0.0, 0.16),
    };

    let Some(card) = active_card else {
        return build_empty_deck_card(ctx, shadow);
    };

    let base = Element::column(Role::Region)
        .selection_region(crate::features::chats::card_passage_region(&card.id))
        .with_test_id("active-deck-card")
        .guard_presses(card.id.clone())
        .with_label(card.title.clone())
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(shadow);

    let mut shown = match card.kind {
        DeckCardKind::Chat => crate::features::chats::standalone_card(ctx, base),
        DeckCardKind::Results => build_results_card(ctx, base, card, active_idx, total),
        DeckCardKind::Reply => build_reply_card(ctx, base, card, active_idx, total),
        DeckCardKind::McpSetup => build_mcp_setup_card(ctx, base, card, active_idx, total),
        DeckCardKind::Plan => build_plan_card(ctx, base, card, active_idx, total),
        DeckCardKind::Decision => build_decision_card(ctx, base, card, active_idx, total),
        DeckCardKind::Permission => build_permission_card(ctx, base, card, active_idx, total),
        DeckCardKind::Approval => build_approval_card(ctx, base, card, active_idx, total),
        DeckCardKind::Review | DeckCardKind::Audit => {
            build_review_card(ctx, base, card, active_idx, total)
        }
        DeckCardKind::Failed => build_failed_card(ctx, base, card, active_idx, total),
        DeckCardKind::Blocked => build_blocked_card(ctx, base, card, active_idx, total),
    };
    if let Some(strip) = unblocked_strip(ctx, card) {
        shown.children.insert(1, strip);
    }
    if let Some(bar) = hold_bar(ctx, card) {
        shown.children.insert(shown.children.len().saturating_sub(1), bar);
    }
    under_parent(ctx, card, shown)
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
    use crate::features::cards::{measure_head_text, wrap_head_items, HeadItem};
    use roger_state::logic::integrations::models::format_task_model_label;
    use roger_state::logic::plan::card_deck::should_show_card_header_title;

    let tokens = ctx.tokens;
    let task = ctx.state.task_by_id(&card.task_id);
    let ticket = short_ticket_label(ctx.state, card);
    let dot_color = card_dot_color(card.kind, tokens);
    let project = ctx
        .state
        .project_name_for(task.and_then(|t| t.project_id.as_deref()))
        .filter(|s| !s.is_empty());

    let kind_label = card.kind.label();
    let kind_font = FontKind::Sans.tracked(11.0 * 0.02);
    let mut items = vec![HeadItem::without_sep(
        hstack(6.0)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
            .child(dot_el(dot_color, 6.0))
            .child(label(kind_label, 11.0, FontWeight::SemiBold, dot_color).with_letter_spacing_em(0.02)),
        12.0 + measure_head_text(kind_label, kind_font, 11.0, FontWeight::SemiBold),
    )];

    if !ticket.is_empty() {
        let is_issue_key = task.and_then(assigned_issue_key).is_some();
        let width = if is_issue_key {
            measure_head_text(&ticket, FontKind::Sans, 11.0, FontWeight::SemiBold)
        } else {
            measure_head_text(&ticket, FontKind::Mono, 11.0, FontWeight::Medium)
        };
        let ticket_el = if is_issue_key {
            crate::features::status_chips::issue_linked_text(
                ctx,
                &ticket,
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: false,
                },
                false,
            )
            .with_style(LayoutStyle::default().shrink(0.0))
        } else {
            Element::text(
                ticket,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0))
        };
        items.push(HeadItem::new(ticket_el, width));
    }

    for chip in source_thread_chips(ctx, task, "card") {
        items.push(HeadItem::new(chip, 80.0));
    }

    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let body_heading = decision.map(|d| d.title.as_str()).filter(|s| !s.is_empty());
    if let Some(t) = task {
        if should_show_card_header_title(Some(t.title.as_str()), body_heading) {
            let mut title_el = crate::features::status_chips::issue_linked_text(
                ctx,
                t.title.as_str(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: false,
                },
                false,
            )
            .ellipsis();
            title_el.style.max_width = Dim::Px(260.0);
            title_el.style.flex_shrink = 0.0;
            let width =
                measure_head_text(&t.title, FontKind::Sans, 11.0, FontWeight::Medium).min(260.0);
            items.push(HeadItem::new(
                title_el.with_tooltip(t.title.clone()),
                width,
            ));
        }
    }

    if let Some(proj) = project.as_deref() {
        let width = measure_head_text(proj, FontKind::Sans, 11.0, FontWeight::Regular);
        items.push(HeadItem::new(
            label(proj, 11.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().shrink(0.0)),
            width,
        ));
    }

    if let Some(branch) = task
        .and_then(|t| t.branch.as_deref())
        .filter(|s| !s.is_empty())
    {
        let width = 15.0 + measure_head_text(branch, FontKind::Mono, 11.0, FontWeight::Regular);
        items.push(HeadItem::new(
            hstack(4.0)
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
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
            width,
        ));
    }

    if let Some(node) = task
        .and_then(|t| t.node_name.as_deref())
        .filter(|s| !s.is_empty())
    {
        let width = 15.0 + measure_head_text(node, FontKind::Sans, 11.0, FontWeight::Regular);
        items.push(HeadItem::new(
            hstack(4.0)
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                .with_tooltip(format!("Runs on {node}"))
                .child(Element::icon(IconKind::Server, tokens.text_muted, 11.0))
                .child(label(node, 11.0, FontWeight::Regular, tokens.text_muted)),
            width,
        ));
    }

    if let Some(t) = task {
        if let Some(flag) = crate::features::cards::model_flag(ctx, t) {
            let models = ctx.state.features.settings.models.as_ref();
            let model_text = format_task_model_label(&t.model, models);
            let shown = if model_text.is_empty() {
                t.model.as_str()
            } else {
                model_text.as_str()
            };
            let width =
                measure_head_text(shown, FontKind::Sans.normal(), 11.0, FontWeight::Regular) + 18.0;
            items.push(HeadItem::new(flag, width));
        }
    }

    if let Some(artifact) = card
        .decision_id
        .as_deref()
        .filter(|_| card.kind == DeckCardKind::Plan)
        .and_then(|decision_id| ctx.state.plan_artifact(decision_id, &card.task_id))
        .filter(|artifact| artifact.version >= 2)
    {
        let suffix = if artifact.edited_by_user { " · You" } else { "" };
        let text = format!("v{}{suffix}", artifact.version);
        let width = measure_head_text(&text, FontKind::Mono, 11.0, FontWeight::SemiBold);
        items.push(HeadItem::new(
            Element::text(
                text,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.accent_text,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
            width,
        ));
    }

    let plan = decision.filter(|_| card.kind == DeckCardKind::Plan);
    let has_stepper = plan.is_some_and(|plan| ctx.state.plan_has_stepper(plan));
    let pos_text = if let Some(plan) = plan.filter(|_| has_stepper) {
        let steps = AppState::plan_step_count(plan);
        format!("Step {} / {steps}", ctx.state.plan_step.min(steps - 1) + 1)
    } else {
        format!("{} / {}", active_idx + 1, total)
    };
    let pos_color = if has_stepper
        && plan.is_some_and(|plan| ctx.state.plan_stage(plan) == PlanStage::Approve)
    {
        tokens.success
    } else {
        tokens.text_muted
    };

    let pos_el = Element::text(
        pos_text.clone(),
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
    let (catch_up_btn, catch_up_w) =
        crate::features::cards::catch_up_head_button(ctx, &card.task_id);

    let right = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(8.0).shrink(0.0))
        .child(catch_up_btn)
        .child(autonomy_toggle(
            "card-autonomy-toggle",
            card_auto,
            UiAction::ToggleCardAutonomy(card.task_id.clone()),
            ctx.is_hovered("card-autonomy-toggle"),
            tokens,
        ))
        .child(pos_el);

    let right_w = measure_head_text(&pos_text, FontKind::Mono, 11.0, FontWeight::Regular)
        + 134.0
        + catch_up_w;
    let (wide, compare_wide) = card_widths(ctx, card);
    let left = wrap_head_items(
        items,
        deck_card_inner_width(ctx, wide, compare_wide) - right_w,
        tokens,
    );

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

fn card_relations(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let task = ctx.state.task_by_id(&card.task_id)?;
    crate::features::status_chips::relations_strip(ctx, task, false)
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
    let has_stepper = decision.is_some_and(|d| ctx.state.plan_has_stepper(d));
    let approve_step = decision
        .map_or(1, AppState::plan_step_count)
        .saturating_sub(1);
    let plan_step = if has_stepper {
        ctx.state.plan_step.min(approve_step)
    } else {
        0
    };
    let decision_id = card
        .decision_id
        .clone()
        .unwrap_or_else(|| card.id.clone());

    let asking = matches!(stage, PlanStage::Question { .. });
    if asking && ctx.state.decision_discuss_open {
        return base.child(decision_chat(ctx, &decision_id));
    }

    let stepper = has_stepper.then(|| {
        let sep = || {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(2.0).align(Align::Center).shrink(0.0))
                .child(Element::text(
                    "›",
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.border_medium,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
        };

        let mut crumbs = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(4.0)
                    .min_w(0.0)
                    .shrink(1.0),
            )
            .child(plan_step_tab("plan-step-0", "Plan", 0, plan_step, ctx));
        for step in 1..approve_step {
            crumbs = crumbs.child(sep()).child(plan_step_tab(
                &format!("plan-step-{step}"),
                &format!("Decision {step}"),
                step,
                plan_step,
                ctx,
            ));
        }
        crumbs = crumbs.child(sep()).child(plan_step_tab(
            &format!("plan-step-{approve_step}"),
            "Approve",
            approve_step,
            plan_step,
            ctx,
        ));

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
            .child(crumbs);
        if asking {
            let button = discuss_button(ctx, "plan-step-discuss", &decision_id);
            stepper = stepper.child(spacer()).child(button);
        } else if let Some(pill) = crate::features::cards::plan_side_branch_pill(ctx, &decision_id) {
            stepper = stepper.child(spacer()).child(pill);
        }
        stepper
    });

    let body = match stage {
        PlanStage::Document => build_plan_step_doc(ctx, card, decision),
        PlanStage::Question { .. } => build_plan_step_decision(ctx, card, decision),
        PlanStage::Approve => build_plan_step_approve(ctx, card, decision),
    };

    let note_placeholder = if has_stepper && stage == PlanStage::Approve {
        "Add build guidance, or send changes to revise the plan…"
    } else if matches!(stage, PlanStage::Question { .. }) {
        "Add a note or nuance for this decision… (optional)"
    } else {
        "Add a note or nuance for this plan… (optional)"
    };
    let note_id = card.decision_id.as_deref().unwrap_or(&card.id);
    let note_dock = note_dock(ctx, "plan-note", note_id, note_placeholder);

    let artifact_count = ctx.state.artifacts_for_task(&card.task_id).len();
    let next_label = if plan_step + 1 == approve_step {
        "Review & Approve"
    } else if plan_step == 0 {
        "Start Decisions"
    } else {
        "Next decision"
    };
    let primary_cta = if !has_stepper || stage == PlanStage::Approve {
        button_with_kbd(
            "decision-approve",
            "Approve & Build",
            ButtonVariant::Primary,
            Some(IconKind::Check),
            None,
            Some("⌘1"),
            UiAction::ApproveDecision {
                decision_id: decision_id.clone(),
            },
            ctx.is_hovered("decision-approve"),
            ctx.is_focused("decision-approve"),
            tokens,
        )
    } else {
        button_with_kbd(
            "decision-next-step",
            next_label,
            ButtonVariant::Primary,
            None,
            Some(IconKind::ArrowRight),
            Some("⌘1"),
            UiAction::SetPlanStep(plan_step + 1),
            ctx.is_hovered("decision-next-step"),
            ctx.is_focused("decision-next-step"),
            tokens,
        )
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
    if has_stepper && plan_step > 0 {
        footer = footer.child(button_with_kbd(
            "plan-step-back",
            "Back",
            ButtonVariant::Ghost,
            Some(IconKind::ArrowLeft),
            None,
            None,
            UiAction::SetPlanStep(plan_step - 1),
            ctx.is_hovered("plan-step-back"),
            ctx.is_focused("plan-step-back"),
            tokens,
        ));
    }
    if artifact_count > 0 {
        footer = footer.child(button_with_kbd(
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
        ));
    }
    let revise = UiAction::ReviseDecision {
        decision_id: card.decision_id.clone().unwrap_or_default(),
    };
    footer = footer.child(spacer());
    if has_stepper && stage == PlanStage::Document {
        if let Some((ref return_id, return_step)) = ctx.state.features.cards.return_to_decision_step
        {
            if return_id == &decision_id && return_step > 0 && return_step < approve_step {
                footer = footer.child(button_with_kbd(
                    "plan-return-to-decision",
                    format!("Return to Decision {return_step}"),
                    ButtonVariant::Ghost,
                    None,
                    Some(IconKind::ArrowRight),
                    None,
                    UiAction::SetPlanStep(return_step),
                    ctx.is_hovered("plan-return-to-decision"),
                    ctx.is_focused("plan-return-to-decision"),
                    tokens,
                ));
            }
        }
    }
    let queued_notes = decision.map_or(0, |d| ctx.state.queued_section_notes_count(d));
    if let Some(buttons) = hold_buttons(ctx, card, revise.clone()) {
        footer = footer.children(buttons);
    } else {
        if queued_notes > 0 {
            footer = footer.child(
                button_with_kbd(
                    "plan-revise-notes",
                    format_revise_plan_label(queued_notes),
                    ButtonVariant::Secondary,
                    Some(IconKind::MessageSquare),
                    None,
                    None,
                    revise,
                    ctx.is_hovered("plan-revise-notes"),
                    ctx.is_focused("plan-revise-notes"),
                    tokens,
                )
                .with_tooltip(
                    "Send notes & feedback to revise the plan read-only without starting code edits",
                ),
            );
        }
        footer = footer.child(primary_cta);
    }

    let side = plan_side_chat(ctx, card);
    let mut base = base
        .child(build_card_head(ctx, card, active_idx, total))
        .children(card_relations(ctx, card));
    if let Some(decision) = decision {
        if let Some(strip) = plan_reply_strip(ctx, decision) {
            base = base.child(divider(tokens)).child(strip);
        }
        let (pane, replaced) = plan_reply_pane(ctx, base, decision);
        if replaced {
            return pane;
        }
        base = pane;
    }
    if let Some(stepper) = stepper {
        base = base.child(divider(tokens)).child(stepper);
    }
    let above_plan = base.children.len();
    if side.is_none() {
        base = base.child(divider(tokens));
    }

    let artifacts = decision.and_then(|decision| {
        build_plan_artifact_stage(ctx, decision, &card.task_id, plan_step == 0)
    });
    let mut base = base.child(body).children(artifacts);
    if !asking {
        base = base.child(divider(tokens)).child(note_dock);
    }
    let base = base.child(divider(tokens));
    let base = match decision.and_then(|decision| unmerged_bar(ctx, decision)) {
        Some(bar) => base.child(bar),
        None => base,
    };
    let base = base.child(footer);
    let Some(chat) = side else {
        return base;
    };
    let (_, right, canvas_w) = deck_insets(ctx, true);
    let width = deck_max_width(ctx, false, true).min(canvas_w - right * 2.0);
    beside_side_chat(ctx, base, above_plan, chat, width)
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
    } else if completed {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };
    let weight = if active {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };

    let underline = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(1.5).shrink(0.0))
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
    label_row = label_row.child(Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size: 11.0,
            weight,
            line_height: 1.45,
            color: fg,
            align: TextAlign::Left,
            wrap: false,
        },
    ));

    Element::column(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_selected(active)
        .with_action(UiAction::SetPlanStep(step))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::column()
                .padding(Edges::new(9.0, 6.0, 0.0, 6.0))
                .gap(7.5)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label_row)
        .child(underline)
}

fn build_plan_step_doc(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
) -> Element {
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
                    line_height: 1.32,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_letter_spacing_em(-0.018)
            .with_role(Role::Heading),
        )
        .child(spacer())
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
                .children(crate::features::cards::plan_side_chat_button(ctx, card))
                .children(plan_edit_button(ctx, card))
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
                                .px(6.0)
                                .py(3.0)
                                .shrink(0.0),
                        )
                        .with_radius(6.0)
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
                                tokens.text_strong
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(Element::icon(
                            IconKind::ArrowUpRight,
                            if ctx.is_hovered("plan-full-screen") {
                                tokens.text_strong
                            } else {
                                tokens.text_muted
                            },
                            12.0,
                        )),
                ),
        );

    let issue = ctx
        .state
        .task_by_id(&card.task_id)
        .and_then(assigned_issue_key);

    let ticket_top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(7.0))
        .child(label(ticket, 11.0, FontWeight::SemiBold, tokens.accent_text))
        .child(label(
            ticket_title,
            12.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let ticket_desc = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full())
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

    let decision_id = card.decision_id.as_deref().unwrap_or_default();
    let spec = ctx.state.plan_artifact(decision_id, &card.task_id);
    let spec_content = spec.and_then(|artifact| ctx.state.artifact_text(&artifact.id));
    let spec_request = spec.map(|artifact| ArtifactCommand::Content {
        artifact_id: artifact.id.clone(),
    });

    let mut top = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(title_row);
    if ctx.state.connection.is_demo() {
        top = top.child(linear_box);
    } else if let Some(context) =
        issue.and_then(|key| ticket_context(ctx, card.decision_id.as_deref()?, key))
    {
        top = top.child(context);
    }
    let summary_text = ctx
        .state
        .decision_by_id(decision_id)
        .map(|decision| decision.summary.as_str())
        .filter(|summary| !summary.trim().is_empty());
    if let Some(summary) = summary_text.filter(|_| !ctx.state.connection.is_demo()) {
        let key = format!("plan-doc-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        top = top.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(summary, tokens)),
        );
    }

    let mut body = scroll_area(ctx.ui, "plan-document", tokens)
        .with_label("Plan")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 20.0))
                .gap(16.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(crate::features::cards::catch_up_block(ctx, card))
        .child(top);

    if let Some(editor) = plan_editor(ctx, card) {
        return body.child(editor);
    }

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
    } else if let Some(sections) = plan_sections(ctx, decision_id, &card.task_id) {
        body = body.child(sections);
    } else if let Some(md) = spec_content {
        let key = format!("plan-spec-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let markdown = MarkdownView {
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(md, tokens)),
        );
    } else if let Some(error) = spec_request
        .clone()
        .and_then(|request| ctx.state.load_error(request))
    {
        body = body.child(paragraph(error, 12.0, tokens.danger, 1.45));
    } else if spec_request.is_some_and(|request| ctx.state.is_loading(request)) {
        body = body.child(paragraph("Loading the plan…", 12.0, tokens.text_muted, 1.45));
    } else if !ctx.state.connection.is_demo() {
        let summary = ctx
            .state
            .decision_by_id(decision_id)
            .map(|decision| decision.summary.as_str())
            .filter(|summary| !summary.trim().is_empty())
            .unwrap_or(card.summary.as_str());
        let key = format!("plan-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(summary, tokens)),
        );
    }

    if let Some(dec) = decision.filter(|d| !ctx.state.plan_has_stepper(d)) {
        if let Some(row) = plan_build_model_row(ctx, dec, false) {
            body = body.child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(0.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(row),
            );
        }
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
    let mut container = scroll_area(ctx.ui, "plan-decision-body", tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .grow(1.0)
            .shrink(1.0)
            .min_h(0.0)
            .clip(),
    );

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

        let question_id = question.map_or(dec.id.as_str(), |q| q.id.as_str());
        let is_other = ctx
            .state
            .is_option_selected(&dec.id, question_id, PLAN_OTHER_OPTION_ID);
        let has_step_note = !ctx
            .state
            .step_note_value(&dec.id, question_id)
            .trim()
            .is_empty()
            || !ctx
                .state
                .question_attachments(&dec.id, question_id)
                .is_empty();

        let mut eyebrow = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                format!("Decision {} of {total_questions}", index + 1),
                11.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ));
        if has_step_note {
            eyebrow = eyebrow.child(label(
                "Note queued",
                11.0,
                FontWeight::Medium,
                tokens.warning,
            ));
        }

        let header = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(20.0, 22.0, 16.0, 22.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .child(eyebrow)
            .child(
                crate::features::status_chips::status_linked_text(
                    ctx,
                    &card.task_id,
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
                    false,
                )
                .with_letter_spacing_em(-0.018)
                .with_role(Role::Heading),
            );

        let view_in_plan_hovered = ctx.is_hovered("plan-view-in-plan");
        let view_in_plan_fg = if view_in_plan_hovered {
            tokens.text_strong
        } else {
            tokens.text_muted
        };
        let mut view_in_plan_btn = Element::row(Role::Button)
            .with_test_id("plan-view-in-plan")
            .with_label("View in Plan")
            .with_action(
                CardsAction::ViewInPlan {
                    decision_id: dec.id.clone(),
                    heading: section_heading.map(str::to_string),
                }
                .into(),
            )
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 3.0))
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(6.0)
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
            } else if let Some(section) = ctx
                .state
                .features
                .cards
                .plan_view
                .as_ref()
                .and_then(|view| find_display_section_by_heading(&view.sections, heading))
                .filter(|section| !section.body.trim().is_empty())
            {
                let marks = crate::features::status_chips::status_marks(ctx);
                let excerpt_key = format!("plan-excerpt-{}-{}", dec.id, section.id);
                let doc_view = ctx.state.features.documents.view(&excerpt_key);
                let doc_key = excerpt_key.clone();
                let doc_task = card.task_id.clone();
                let events = move |event| {
                    Some(
                        roger_core::DocumentsAction::Event {
                            document: doc_key.clone(),
                            task_id: Some(doc_task.clone()),
                            event,
                        }
                        .into(),
                    )
                };
                let md = MarkdownView {
                    options: crate::features::status_chips::md_options(ctx),
                    statuses: Some(&marks),
                    events: Some(&events),
                    state: Some(&doc_view),
                    ..MarkdownView::new(&excerpt_key)
                };
                let excerpt_body = Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(4.0, 0.0, 4.0, 18.0))
                            .shrink(0.0),
                    )
                    .child(md.view(&section.body, tokens));
                anchored_context = anchored_context.child(excerpt_body);
            }
            anchored_context
        });

        let list = decision_option_list_with(ctx, dec, "Plan decision options", true, false)
            .child(divider(tokens));
        let note_placeholder = if is_other {
            "Write your custom answer for this decision…"
        } else {
            "Add a note or nuance for this decision… (optional)"
        };
        let inline_note = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 14.0))
                    .shrink(0.0),
            )
            .child(step_note(ctx, &dec.id, question_id, note_placeholder));

        container = container
            .children(crate::features::cards::catch_up_block_padded(ctx, card))
            .child(header)
            .child(divider(tokens));
        if let Some(anchored_context) = anchored_context {
            container = container.child(anchored_context).child(divider(tokens));
        }
        container = container.child(list).child(inline_note);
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

    let questions_count = decision.map_or(0, |d| plan_questions(d).len());
    let show_reread = decision
        .is_some_and(|d| ctx.state.plan_has_stepper(d) && ctx.state.plan_is_document_first(d));
    let mut top_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            match questions_count {
                0 => "Plan ready for review".to_string(),
                1 => "Ready to approve · 1 decision settled".to_string(),
                count => format!("Ready to approve · {count} decisions settled"),
            },
            11.0,
            FontWeight::SemiBold,
            tokens.success,
        ));
    if show_reread {
        top_row = top_row.child(spacer()).child(reread_btn);
    }

    let summary_text = decision
        .and_then(|d| {
            let summary = d.summary.trim();
            if !summary.is_empty() {
                Some(summary)
            } else {
                let question = d.question.trim();
                (!question.is_empty()).then_some(question)
            }
        })
        .unwrap_or_default();

    let settled_header = (questions_count > 0).then(|| {
        Element::row(Role::Region)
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
            ))
    });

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
        .child(crate::features::status_chips::status_linked_text(
            ctx,
            &card.task_id,
            summary_text,
            TextStyle {
                font: FontKind::Sans,
                size: 13.0,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: true,
            },
            false,
        ))
        .children(settled_header);

    let mut body = scroll_area(ctx.ui, "plan-approve-body", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(0.0, 0.0, 20.0, 0.0))
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(crate::features::cards::catch_up_block_padded(ctx, card))
        .child(upper);

    if let Some(dec) = decision.filter(|_| questions_count > 0) {
        let answers = ctx.state.answers(&dec.id);
        let mut settled_list = Element::column(Role::List)
            .with_label("Settled decisions")
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens));
        for (index, question) in plan_questions(dec).into_iter().enumerate() {
            let answer = answers.get(&question.id);
            let q_files = ctx.state.question_attachments(&dec.id, &question.id);
            let failed_files = ctx.state.question_failed_attachments(&dec.id, &question.id);
            let option = answer.and_then(|a| question.options.iter().find(|o| o.id == a.option_id));
            let fallback = if q_files.is_empty() {
                "Not answered yet"
            } else {
                "See attached files"
            };
            let chosen = option
                .map(|option| option.label.as_str())
                .or_else(|| answer.map(|a| a.custom_text.trim()))
                .filter(|text| !text.is_empty())
                .unwrap_or(fallback);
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
            let note_text = answer
                .filter(|a| !a.is_custom())
                .map(|a| a.note.trim())
                .filter(|n| !n.is_empty());
            if let Some(note_text) = note_text {
                settled_row = settled_row.child(Element::text(
                    format!("Note: {note_text}"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.warning,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ));
            }
            if !q_files.is_empty() {
                let count = q_files.len();
                let noun = if count == 1 { "file" } else { "files" };
                settled_row = settled_row.child(Element::text(
                    format!("{count} {noun}"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            }
            if failed_files > 0 {
                let noun = if failed_files == 1 { "file" } else { "files" };
                settled_row = settled_row.child(Element::text(
                    format!("{failed_files} {noun} failed to upload"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            }
            if row_hovered {
                settled_row = settled_row.with_background(tokens.bg_surface_hover);
            }
            settled_list = settled_list.child(settled_row).child(divider(tokens));
        }
        body = body.child(settled_list);
    } else if let Some(dec) = decision.filter(|d| !d.options.is_empty()) {
        body = body
            .child(decision_option_list_with(ctx, dec, "Plan options", false, false))
            .child(divider(tokens));
    }

    if let Some(row) = decision.and_then(|dec| plan_build_model_row(ctx, dec, true)) {
        body = body.child(row);
    }

    body
}

fn plan_build_model_row(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    top_gap: bool,
) -> Option<Element> {
    let offer = ctx.state.plan_build_model_offer(decision)?;
    let tokens = ctx.tokens;
    let switch_id = "plan-build-model-switch";
    let copy = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0),
        )
        .child(Element::text(
            offer.title.clone(),
            TextStyle {
                font: FontKind::Sans,
                size: 12.0,
                weight: FontWeight::Medium,
                line_height: 1.35,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: true,
            },
        ))
        .child(Element::text(
            offer.description,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: true,
            },
        ));
    let switch = Element::row(Role::Switch)
        .with_test_id(switch_id)
        .with_label(offer.title)
        .with_style(LayoutStyle::row().shrink(0.0))
        .with_radius(8.0)
        .with_action(
            roger_core::CardsAction::SetBuildModel {
                decision_id: decision.id.clone(),
                enabled: !offer.checked,
            }
            .into(),
        )
        .with_focusable(true)
        .with_checked(Some(offer.checked))
        .with_cursor(CursorKind::Pointer)
        .child(crate::features::settings::widgets::switch_sm_animated(
            ctx.ui,
            switch_id,
            offer.checked,
            tokens,
        ));
    let mut row = Element::row(Role::Region)
        .with_test_id("plan-build-model-row")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(14.0)
                .shrink(0.0),
        )
        .child(copy)
        .child(switch);
    if offer.checked {
        row = row.with_background(tokens.bg_surface_hover);
    }
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(if top_gap { 16.0 } else { 0.0 }, 0.0, 0.0, 0.0))
                    .shrink(0.0),
            )
            .child(divider(tokens))
            .child(row)
            .child(divider(tokens)),
    )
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
        return base.child(decision_chat(ctx, &decision_id));
    }

    let discuss_btn = discuss_button(ctx, "decision-discuss", &decision_id);

    let eyebrow_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(
            label("Mid-flight decision", 11.0, FontWeight::SemiBold, tokens.warning)
                .with_letter_spacing_em(0.02),
        )
        .child(discuss_btn);

    let title_text = decision
        .map(|d| d.title.as_str())
        .filter(|s| !s.trim().is_empty());
    let mut top_body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, 16.0, 22.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .child(eyebrow_row);
    if let Some(title) = title_text.filter(|t| t.trim() != question_text.trim()) {
        top_body = top_body
            .child(
                Element::text(
                    title,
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
                .with_letter_spacing_em(-0.018)
                .with_role(Role::Heading),
            )
            .child(crate::features::status_chips::status_linked_text(
                ctx,
                &card.task_id,
                question_text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.5,
                    weight: FontWeight::Regular,
                    line_height: 1.55,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
                false,
            ));
    } else {
        top_body = top_body.child(
            Element::text(
                title_text.unwrap_or(question_text),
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
            .with_letter_spacing_em(-0.018)
            .with_role(Role::Heading),
        );
    }

    let summary_src = decision
        .map(|d| d.summary.as_str())
        .filter(|s| !s.is_empty() && s.trim() != question_text.trim())
        .unwrap_or(card.summary.as_str());
    if !summary_src.trim().is_empty() && summary_src.trim() != question_text.trim() {
        let key = format!("decision-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let summary = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        top_body = top_body.child(summary.view(summary_src, tokens));
    }

    let radio_list = decision.map_or_else(
        || Element::column(Role::List).with_label("Decision options"),
        |dec| decision_option_list(ctx, dec, "Decision options").child(divider(tokens)),
    );

    let later_questions =
        decision.is_some_and(|d| ctx.state.plan_step + 1 < d.questions.len());
    let note_id = card.decision_id.as_deref().unwrap_or(&card.id);
    let field = roger_state::fields::note_field(note_id);
    let draft = roger_state::features::cards::decision_draft_key(note_id);
    let dec_note = Element::column(Role::Region)
        .with_test_id("decision-note-dock")
        .with_style(LayoutStyle::column().w_full().px(22.0).py(12.0).shrink(0.0))
        .child(flat_composer(
            ctx,
            &crate::features::composer::Composer {
                field: &field,
                draft: &draft,
                value: ctx.state.decision_note(note_id),
                placeholder: "Anything to add? (optional nuance, pasted image, or quote)",
                lines: 1..=5,
                submit: CardsAction::SubmitNote.into(),
                send_label: "Send decision",
                stop: None,
                catch_all: false,
            },
        ));
    let dec_body = scroll_area(ctx.ui, "decision-card-body", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(crate::features::cards::catch_up_block_padded(ctx, card))
        .child(top_body)
        .children(decision.and_then(|decision| build_decision_artifact_stage(ctx, decision)))
        .child(radio_list)
        .child(dec_note);

    let artifact_count = ctx
        .state
        .artifacts
        .iter()
        .filter(|a| a.task_id == card.task_id)
        .count();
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
            "Dismiss",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ));
    if artifact_count > 0 {
        footer = footer.child(button_with_kbd(
            "decision-artifacts",
            format!("Artifacts ({artifact_count})"),
            ButtonVariant::Ghost,
            Some(IconKind::Layers),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Artifacts,
            },
            ctx.is_hovered("decision-artifacts"),
            ctx.is_focused("decision-artifacts"),
            tokens,
        ));
    }
    let footer = footer.child(spacer());
    let send = UiAction::ApproveDecision {
        decision_id: card.decision_id.clone().unwrap_or_default(),
    };
    let has_selection = decision.is_some_and(|dec| {
        let answers = ctx.state.answers(&dec.id);
        let qid = plan_questions(dec)
            .get(ctx.state.plan_step)
            .map(|q| q.id.as_str())
            .unwrap_or(&dec.id);
        answers.get(qid).is_some_and(|a| !a.option_id.is_empty())
    });
    let has_note = !ctx.state.decision_note(note_id).trim().is_empty()
        || ctx
            .state
            .features
            .composer
            .extras
            .get(&draft)
            .is_some_and(|e| *e != Default::default());
    let primary_label = if later_questions {
        "Next question"
    } else if has_selection {
        "Confirm choice"
    } else {
        "Send decision"
    };
    let can_submit = later_questions || has_selection || has_note;
    let mut primary = button_with_kbd(
        "decision-approve",
        primary_label,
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
    );
    if !can_submit {
        primary = primary.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    let footer = footer.children(hold_buttons(ctx, card, send).unwrap_or_else(|| vec![primary]));

    base.child(build_card_head(ctx, card, active_idx, total))
        .children(card_relations(ctx, card))
        .child(divider(tokens))
        .child(dec_body)
        .child(divider(tokens))
        .child(footer)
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

pub(crate) fn bottom_left_lifted(ctx: &RenderCtx<'_>) -> bool {
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    if compute_threads_dock_layout(stage_w).lift_pill_above_launcher {
        return true;
    }
    let has_update_pill = ctx.state.app_update_pill().is_some()
        || ctx.state.agent_update_pill().is_some()
        || derive_dev_backend_update_display(Some(&ctx.state.dev_backend_status)).is_some();
    stage_w < 1390.0 && has_update_pill
}

fn build_bottom_left_controls(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let settings_btn = frameless_icon_text_btn(
        "open-settings-btn",
        "Settings",
        IconKind::Settings,
        UiAction::OpenSettings(SettingsSection::General),
        ctx.is_hovered("open-settings-btn"),
        ctx.is_pressed("open-settings-btn"),
        tokens,
    )
    .with_tooltip("Settings (⌘,)");

    let models_btn = frameless_icon_text_btn(
        "open-models-btn",
        "Models",
        IconKind::Cpu,
        UiAction::OpenSetup(SetupStep::Models),
        ctx.is_hovered("open-models-btn"),
        ctx.is_pressed("open-models-btn"),
        tokens,
    )
    .with_tooltip("Choose models");

    let target_bottom = if bottom_left_lifted(ctx) { 86.0 } else { 16.0 };
    let bottom = ctx.ui.motion.value("bottom-left:bottom", target_bottom);

    let mut row = Element::row(Role::Region)
        .with_test_id("bottom-left-controls")
        .with_label("Bottom left controls")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(bottom, 16.0))
                .align(Align::Center)
                .gap(6.0),
        )
        .with_motion("bottom-left:bottom", target_bottom, target_bottom, 180, Ease::Out)
        .child(settings_btn)
        .child(models_btn)
        .children(crate::features::shell::update_pills(ctx));

    if let Some(dev_update) =
        derive_dev_backend_update_display(Some(&ctx.state.dev_backend_status))
    {
        row = row.child(build_dev_backend_pill(ctx, &dev_update, tokens));
    }

    row
}

fn build_dev_backend_pill(
    ctx: &RenderCtx<'_>,
    display: &DevBackendUpdateDisplay,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = ctx.is_hovered("dev-backend-pill");
    let focused = ctx.is_focused("dev-backend-pill");
    let target_opacity = if hovered || focused || display.busy || display.is_error {
        1.0
    } else {
        0.78
    };
    let opacity = ctx
        .ui
        .motion
        .value("dev-backend-pill:opacity", target_opacity);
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
            Some(IconKind::ArrowUpCircle),
            tokens.accent_text,
        )
    } else if display.busy {
        (
            tokens.bg_surface,
            tokens.border_medium,
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::Loader2),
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
            Some(IconKind::ArrowUpCircle),
            tokens.accent_text,
        )
    };

    let mut pill = Element::row(Role::Button)
        .with_test_id("dev-backend-pill")
        .with_label(&display.aria_label)
        .with_tooltip(&display.tooltip)
        .with_disabled(display.busy)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(11.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_motion(
            "dev-backend-pill:opacity",
            target_opacity,
            target_opacity,
            100,
            Ease::Out,
        )
        .with_effects(opacity, 0.0, 0.0)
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
    pressed: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fg = if pressed || hovered {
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
                .px(9.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 14.0))
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if pressed {
        el = el.with_background(tokens.bg_selected);
    } else if hovered {
        el = el.with_background(tokens.sidebar_row_hover);
    }
    el
}

fn build_launcher_bar(ctx: &RenderCtx<'_>) -> Element {
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let max_w = if is_quiet_light_orbit(ctx) {
        500.0
    } else {
        680.0
    };
    let pill_w = (stage_w - 40.0).clamp(320.0, max_w);
    let pill_left = ((stage_w - pill_w) * 0.5).max(20.0);

    let mut launcher = crate::features::composer::launcher::launcher(ctx, pill_left, pill_w);
    if ctx.state.canvas_mode == CanvasMode::Cards && ctx.state.first_load().is_none() {
        let top = if crate::features::composer::launcher::has_echo(ctx) {
            4.0
        } else {
            28.0
        };
        launcher.style.inset = None;
        launcher.style.margin = Edges::new(top, 0.0, 10.0, pill_left);
    }
    launcher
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

fn dot_el(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}

pub(crate) fn card_dot_color(kind: DeckCardKind, tokens: &ResolvedTokens) -> Color {
    match kind {
        DeckCardKind::Plan => tokens.success,
        DeckCardKind::Decision => tokens.warning,
        DeckCardKind::Permission | DeckCardKind::Approval => tokens.danger,
        DeckCardKind::Review => tokens.accent_text,
        DeckCardKind::Audit => tokens.accent_text,
        DeckCardKind::Failed => tokens.danger,
        DeckCardKind::Blocked => tokens.text_muted,
        DeckCardKind::Results | DeckCardKind::Chat => tokens.accent_text,
        DeckCardKind::Reply => tokens.warning,
        DeckCardKind::McpSetup => tokens.accent_text,
    }
}

pub(crate) fn short_ticket_label(state: &AppState, card: &DeckCard) -> String {
    let Some(task) = state.task_by_id(&card.task_id) else {
        return card.kind.label().to_string();
    };
    let prefixes = state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    thread_ticket_id(task, &prefixes).unwrap_or_else(|| card.kind.label().to_string())
}

fn decision_option_list(ctx: &RenderCtx<'_>, dec: &OrchDecision, name: &str) -> Element {
    decision_option_list_with(ctx, dec, name, true, true)
}

fn decision_option_list_with(
    ctx: &RenderCtx<'_>,
    dec: &OrchDecision,
    name: &str,
    allow_custom_opt: bool,
    show_inline_custom: bool,
) -> Element {
    let tokens = ctx.tokens;
    let question_id = ctx.state.current_question_id(dec);
    let question = dec.questions.iter().find(|q| q.id == question_id);
    let options = question.map_or(&dec.options, |question| &question.options);
    let allow_custom = allow_custom_opt && question.is_none_or(|question| question.allow_custom);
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
    let other_desc = if show_inline_custom {
        "Write your own answer."
    } else {
        "Write custom direction for this decision below."
    };
    list = list.child(flat_radio_option(
        &other_id,
        "Something else",
        Some(other_desc),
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
    if writing && show_inline_custom {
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
