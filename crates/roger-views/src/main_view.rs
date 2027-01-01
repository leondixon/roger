use roger_core::{
    Bounce, CanvasMode, Color, Ease, Edges, IconKind, LiveMotion, ResolvedTokens, Role, Size,
    TextMeasurer, Wave,
};
use roger_kit::{tooltip_layer, Interaction};
use roger_layout::{AbsoluteInset, Element, LayoutStyle};
use roger_state::{AppState, DeckCard};
use roger_text::FontEngine;
use std::sync::OnceLock;

static FALLBACK_FONTS: OnceLock<FontEngine> = OnceLock::new();

pub struct RenderCtx<'a> {
    pub state: &'a AppState,
    pub tokens: &'a ResolvedTokens,
    pub viewport: Size,
    pub time_sec: f32,
    pub ui: &'a Interaction,
    pub focused_test_id: Option<&'a str>,
    pub hovered_test_id: Option<&'a str>,
    pub hot_reload_generation: u64,
    pub(crate) measurer: Option<&'a dyn TextMeasurer>,
    pub(crate) precomputed_dock: Option<&'a roger_state::features::dock::DockThreads<'a>>,
    pub(crate) cached_deck_cards: std::cell::OnceCell<Vec<DeckCard>>,
}

pub const COMPACT_BELOW: f32 = 600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFactor {
    Regular,
    Compact,
}

impl FormFactor {
    pub fn for_width(width: f32) -> Self {
        if width < COMPACT_BELOW {
            Self::Compact
        } else {
            Self::Regular
        }
    }
}

impl<'a> RenderCtx<'a> {
    pub fn form_factor(&self) -> FormFactor {
        FormFactor::for_width(self.viewport.width)
    }
    pub fn is_compact(&self) -> bool {
        self.form_factor() == FormFactor::Compact
    }
    pub(crate) fn measurer(&self) -> &dyn TextMeasurer {
        self.measurer
            .unwrap_or_else(|| FALLBACK_FONTS.get_or_init(FontEngine::new))
    }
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

    pub fn pulsing(&self, element: Element, wave: Wave) -> Element {
        if self.ui.motion.reduced {
            return element;
        }
        element.with_live(LiveMotion::Pulse(wave), self.wall_time_sec())
    }

    pub fn bouncing(&self, element: Element, bounce: Bounce) -> Element {
        if self.ui.motion.reduced {
            return element;
        }
        element.with_live(LiveMotion::Bounce(bounce), self.wall_time_sec())
    }

    pub fn wall_time_sec(&self) -> f32 {
        let t = self.ui.motion.now() as f32;
        if t > 0.0 {
            t
        } else {
            self.time_sec
        }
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
            measurer: ctx.measurer,
            precomputed_dock: Some(&dock_threads),
            cached_deck_cards: std::cell::OnceCell::new(),
        };
        root = if ctx.is_compact() {
            root.child(crate::features::shell::compact::top_strip(&ws_ctx))
                .child(build_compact_frame(&ws_ctx))
                .children(
                    (!ws_ctx.state.features.shell.new_thread_open)
                        .then(|| crate::features::shell::compact::tab_bar(&ws_ctx)),
                )
        } else {
            root.child(crate::features::shell::build_titlebar(&ws_ctx))
                .child(build_workspace_frame(&ws_ctx))
        };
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

    root = root.children(crate::features::dock::flag_dialog(ctx));
    root = root.children(crate::features::setup::build_setup_modal(ctx));
    // why: Settings opened from a paused card or the project editor has to sit above it.
    let settings_on_top = ctx.state.paused_card_task_id.is_some()
        || ctx.state.features.shell.project_editor.is_some();
    let settings = || crate::features::settings::build_settings_modal(ctx);
    root = root.children((!settings_on_top).then(settings).flatten());
    root = root.children(crate::features::cards::build_paused_card(ctx));
    root = root.children(crate::features::shell::project_modal(ctx));
    root = root.children(settings_on_top.then(settings).flatten());
    root = root.children(crate::features::shell::api_key_modal(ctx));
    root = root.children(crate::features::settings::busy_update_modal(ctx));
    root = root.children(crate::features::settings::transfer_confirm_modal(ctx));
    root = root.children(crate::features::shell::search_palette(ctx));
    root = root.children(crate::features::shell::lightbox(ctx));

    root = root.children(crate::features::shell::notification_overlay(ctx));
    root = root.children(crate::features::chats::selection_toolbar(ctx));
    root = root.children(crate::features::define::popover(ctx));
    root = root.children(crate::features::status_chips::inline_preview(ctx));

    root.children(
        (!ctx.is_compact())
            .then(|| tooltip_layer(ctx.ui, tokens))
            .into_iter()
            .flatten(),
    )
}

fn build_compact_frame(ctx: &RenderCtx<'_>) -> Element {
    let plain = ctx.state.prefs.plain_view;
    Element::column(Role::Region)
        .with_test_id("orchestrator-stage")
        .with_label("Orchestrator stage")
        .with_style(LayoutStyle::column().grow(1.0).min_h(0.0).w_full().clip())
        .with_background(ctx.tokens.bg_chat)
        .children(crate::features::shell::compact::surface(ctx, plain))
}

fn build_workspace_frame(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dock_expanded = crate::features::dock::is_expanded(ctx);
    let plain = ctx.state.prefs.plain_view;

    let glow_tint = tokens.accent_color;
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
            frame = frame.children(crate::features::orbit::build_orbit_stage(ctx, plain));
        }
        CanvasMode::Cards => {
            frame = frame
                .children(crate::features::orbit::build_orbit_backdrop(ctx, plain))
                .child(crate::features::cards::build_card_deck_stage(ctx));
        }
    }

    if dock_expanded {
        frame = frame.child(crate::features::dock::dock(ctx));
    } else {
        frame = frame.child(crate::features::dock::collapsed(ctx));
    }

    frame = frame
        .child(build_launcher_bar(ctx))
        .child(crate::features::shell::build_bottom_left_controls(ctx));

    frame = frame.children(crate::features::linear::elements(ctx));

    frame = frame.children(crate::features::dock::readout(ctx));

    if ctx.state.canvas_mode == CanvasMode::Orbit25 {
        frame = frame.children(crate::features::orbit::build_orbit_style_popover(ctx));
    }

    if ctx.state.repos_popover_open {
        frame = frame.child(crate::overlays::build_indexed_repos_popover(ctx));
    }

    frame
}

fn build_launcher_bar(ctx: &RenderCtx<'_>) -> Element {
    let layout = crate::features::composer::launcher::launcher_layout(ctx);
    let mut launcher =
        crate::features::composer::launcher::launcher(ctx, layout.left, layout.width);
    if ctx.state.canvas_mode == CanvasMode::Cards && ctx.state.first_load().is_none() {
        let top = if crate::features::composer::launcher::has_echo(ctx) {
            4.0
        } else {
            28.0
        };
        launcher.style.inset = None;
        launcher.style.margin = Edges::new(top, 0.0, 10.0, layout.left);
    }
    launcher
}
