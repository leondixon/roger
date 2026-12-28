pub mod abi;
pub mod features;
pub mod main_view;
pub mod overlays;
pub mod quick_entry;

pub use abi::{
    roger_views_abi_version, roger_views_free_buf, roger_views_render_json, roger_views_warmup,
};

use crate::main_view::{build_main_view, RenderCtx};
use crate::quick_entry::build_quick_entry_view;
use roger_core::{
    AccentName, FrameOutput, HotViewRenderRequest, HotViewRenderResponse, ResolvedTokens, Size,
    TextMeasurer, ThemeMode, ViewMode,
};
use roger_kit::Interaction;
use roger_layout::compute_frame;
use roger_state::AppState;
use roger_tokens::TokenBundle;
use std::convert::Infallible;

pub fn resolve_embedded_tokens(theme: ThemeMode, accent: AccentName) -> ResolvedTokens {
    TokenBundle::embedded().resolve(theme, accent, 1)
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub fn render_view(
    state: &AppState,
    tokens: &ResolvedTokens,
    viewport: Size,
    mode: ViewMode,
    time_sec: f32,
    focused_test_id: Option<&str>,
    hovered_test_id: Option<&str>,
    hot_reload_generation: u64,
    measurer: &dyn TextMeasurer,
) -> FrameOutput {
    let mut ui = Interaction::with_focus(focused_test_id, hovered_test_id);
    let settled = ui.settle(tokens, |ui| {
        Ok::<_, Infallible>(render_view_with(
            state,
            tokens,
            viewport,
            mode,
            time_sec,
            ui,
            hot_reload_generation,
            measurer,
        ))
    });
    match settled {
        Ok(frame) => frame,
        Err(never) => match never {},
    }
}

pub fn clear_caches() {
    features::artifacts::clear_caches();
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub fn render_view_with(
    state: &AppState,
    tokens: &ResolvedTokens,
    viewport: Size,
    mode: ViewMode,
    time_sec: f32,
    ui: &Interaction,
    hot_reload_generation: u64,
    measurer: &dyn TextMeasurer,
) -> FrameOutput {
    let ctx = RenderCtx {
        state,
        tokens,
        viewport,
        time_sec,
        ui,
        // why: these views mark focus with a border of their own, which the ring would double.
        focused_test_id: ui
            .focus
            .focused_test_id
            .as_deref()
            .filter(|_| ui.shows_text_focus()),
        hovered_test_id: ui.focus.hovered_test_id.as_deref(),
        hot_reload_generation,
        measurer: Some(measurer),
        precomputed_dock: None,
        cached_deck_cards: std::cell::OnceCell::new(),
    };

    let mut root = match mode {
        ViewMode::Main => build_main_view(&ctx),
        ViewMode::QuickEntry => build_quick_entry_view(&ctx),
    };
    roger_layout::apply_text_tracking(&mut root);

    compute_frame(&root, viewport, measurer)
}

pub fn render_request(
    req: &HotViewRenderRequest,
    measurer: &dyn TextMeasurer,
) -> Result<HotViewRenderResponse, String> {
    let state: AppState = serde_json::from_str(&req.snapshot_json).map_err(|e| e.to_string())?;
    render_request_with_state(&state, req, measurer)
}

pub(crate) fn render_request_with_state(
    state: &AppState,
    req: &HotViewRenderRequest,
    measurer: &dyn TextMeasurer,
) -> Result<HotViewRenderResponse, String> {
    let frame = if req.interaction_json.is_empty() {
        render_view(
            state,
            &req.tokens,
            req.viewport,
            req.mode,
            req.time_sec,
            req.focused_test_id.as_deref(),
            req.hovered_test_id.as_deref(),
            req.hot_reload_generation,
            measurer,
        )
    } else {
        let ui = serde_json::from_str(&req.interaction_json).map_err(|e| e.to_string())?;
        render_view_with(
            state,
            &req.tokens,
            req.viewport,
            req.mode,
            req.time_sec,
            &ui,
            req.hot_reload_generation,
            measurer,
        )
    };
    Ok(HotViewRenderResponse { frame })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        AccentName, CanvasMode, CardsAction, PaintCommand, PermissionTier, PixelSpriteKind, Rect, ThemeMode, UiAction,
        HOT_VIEW_ABI_VERSION,
    };
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    fn assert_in_viewport(bounds: Rect, viewport: Size, name: &str) {
        assert!(
            bounds.width > 0.0 && bounds.height > 0.0,
            "{name} has non-positive bounds: {bounds:?}"
        );
        assert!(
            bounds.x >= -0.5
                && bounds.y >= -0.5
                && bounds.right() <= viewport.width + 0.5
                && bounds.bottom() <= viewport.height + 0.5,
            "{name} bounds {bounds:?} exceed viewport {viewport:?}"
        );
    }

    #[test]
    fn renders_plan_card_and_steps_dark_and_light_within_viewport() {
        let mut state = AppState::demo();
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.composer_text = "Ship native UI".to_string();
        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                1.5,
                Some("launcher-input"),
                Some("decision-next-step"),
                2,
                &engine,
            );

            for id in [
                "roger-window",
                "titlebar",
                "orchestrator-stage",
                "deck-header",
                "deck-tab-0",
                "deck-tab-1",
                "deck-prev",
                "deck-next",
                "active-deck-card",
                "card-autonomy-toggle",
                "plan-step-0",
                "plan-step-1",
                "plan-step-2",
                "plan-note-dock",
                "deck-dismiss",
                "plan-artifacts",
                "decision-next-step",
                "threads-sidebar",
                "threads-list",
                "task-row-otask_fruit_5",
                "linear-pane",
                "bottom-left-controls",
                "open-settings-btn",
                "open-models-btn",
                "launcher-pill",
                "launcher-input",
                "autonomous-toggle",
                "launcher-send",
            ] {
                let node = frame
                    .ui_tree
                    .find_by_test_id(id)
                    .unwrap_or_else(|| panic!("missing test_id '{id}' in theme {theme:?}"));
                assert_in_viewport(node.bounds, viewport, id);
            }

            let titlebar = frame.ui_tree.find_by_test_id("titlebar").unwrap();
            assert_eq!(titlebar.children.len(), 1);

            let card = frame.ui_tree.find_by_test_id("active-deck-card").unwrap();
            let cta = frame.ui_tree.find_by_test_id("decision-next-step").unwrap();
            let dock = frame.ui_tree.find_by_test_id("threads-sidebar").unwrap();
            let launcher = frame.ui_tree.find_by_test_id("launcher-pill").unwrap();
            assert!(cta.bounds.bottom() <= card.bounds.bottom() + 0.5);
            assert!(card.bounds.right() <= dock.bounds.x + 0.5);
            assert!(card.bounds.bottom() <= launcher.bounds.y + 0.5);
            assert_eq!(
                frame.action_for_test_id("decision-next-step"),
                Some(&UiAction::SetPlanStep(1))
            );
            assert_eq!(
                frame.action_for_test_id("launcher-send"),
                Some(&UiAction::SubmitComposer)
            );
            assert!(frame
                .paint_list
                .commands
                .iter()
                .any(|c| matches!(c, PaintCommand::RadialGlow { .. })));
            assert!(frame.paint_list.commands.iter().any(|c| matches!(
                c,
                PaintCommand::PixelArt {
                    sprite: PixelSpriteKind::RogerAppIcon,
                    ..
                }
            )));
            assert!(frame.paint_list.commands.iter().any(|c| matches!(
                c,
                PaintCommand::PixelArt {
                    sprite: PixelSpriteKind::CrewBot(_) | PixelSpriteKind::CrewSprite { .. },
                    ..
                }
            )));
        }

        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        state.apply_action(UiAction::SetPlanStep(1));
        let step1 = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        for id in [
            "option-odec_plan_fruit_5-opt_per_basket",
            "option-odec_plan_fruit_5-opt_per_item",
            "decision-next-step",
        ] {
            let node = step1.ui_tree.find_by_test_id(id).unwrap();
            assert_in_viewport(node.bounds, viewport, id);
        }
        assert_eq!(
            step1.action_for_test_id("decision-next-step"),
            Some(&UiAction::SetPlanStep(2))
        );

        state.apply_action(UiAction::SetPlanStep(2));
        let step2 = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        let approve = step2.ui_tree.find_by_test_id("decision-approve").unwrap();
        assert_in_viewport(approve.bounds, viewport, "decision-approve");
        assert_eq!(
            step2.action_for_test_id("decision-approve"),
            Some(&UiAction::ApproveDecision {
                decision_id: "odec_plan_fruit_5".to_string()
            })
        );
    }

    #[test]
    fn renders_decision_permission_review_and_orbit_views() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        state.apply_action(UiAction::SelectDeckIndex(0));
        let decision_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.5,
            None,
            None,
            1,
            &engine,
        );
        for id in [
            "decision-discuss",
            "option-odec_fruit_4-opt_local_storage",
            "option-odec_fruit_4-opt_session_storage",
            "option-odec_fruit_4-other",
            "decision-approve",
            "deck-dismiss",
        ] {
            let node = decision_frame.ui_tree.find_by_test_id(id).unwrap();
            assert_in_viewport(node.bounds, viewport, id);
        }
        let dec_card = decision_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap();
        let dec_opt = decision_frame
            .ui_tree
            .find_by_test_id("option-odec_fruit_4-opt_local_storage")
            .unwrap();
        let dec_cta = decision_frame
            .ui_tree
            .find_by_test_id("decision-approve")
            .unwrap();
        assert!((dec_opt.bounds.width - dec_card.bounds.width).abs() < 2.5);
        assert!(dec_cta.bounds.bottom() <= dec_card.bounds.bottom() + 0.5);

        state.apply_action(UiAction::SelectDeckIndex(2));
        let perm_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.5,
            None,
            None,
            1,
            &engine,
        );
        for id in ["perm-allow-once", "perm-deny"] {
            let node = perm_frame.ui_tree.find_by_test_id(id).unwrap();
            assert_in_viewport(node.bounds, viewport, id);
        }
        for id in ["perm-allow-session", "perm-always"] {
            assert!(perm_frame.ui_tree.find_by_test_id(id).is_none());
        }
        assert_eq!(
            perm_frame.action_for_test_id("perm-allow-once"),
            Some(&UiAction::from(CardsAction::AnswerPermission {
                permission_id: "perm_pfs_9".to_string(),
                tier: PermissionTier::Once,
                option_id: Some("allow_once".to_string()),
            }))
        );

        state.apply_action(UiAction::SelectDeckIndex(3));
        let review_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.5,
            None,
            None,
            1,
            &engine,
        );
        for id in [
            "active-deck-card",
            "deck-dismiss",
            "review-activity",
            "task-merge-otask_fruit_1",
        ] {
            let node = review_frame.ui_tree.find_by_test_id(id).unwrap();
            assert_in_viewport(node.bounds, viewport, id);
        }
        assert_eq!(
            review_frame.action_for_test_id("task-merge-otask_fruit_1"),
            Some(&UiAction::MergeTask("otask_fruit_1".to_string()))
        );
        let rev_card = review_frame
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap();
        let rev_merge = review_frame
            .ui_tree
            .find_by_test_id("task-merge-otask_fruit_1")
            .unwrap();
        let rev_launcher = review_frame
            .ui_tree
            .find_by_test_id("launcher-pill")
            .unwrap();
        assert!(rev_merge.bounds.bottom() <= rev_card.bounds.bottom() + 0.5);
        assert!(rev_card.bounds.bottom() <= rev_launcher.bounds.y + 0.5);

        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
        let orbit_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            2.25,
            None,
            None,
            1,
            &engine,
        );
        for id in [
            "orbit-ambient",
            "orbit-toolbar",
            "orbit-status-pill",
            "orbit-card-strip",
            "orbit-mode-orbit",
            "threads-sidebar",
            "launcher-pill",
        ] {
            let node = orbit_frame.ui_tree.find_by_test_id(id).unwrap();
            assert_in_viewport(node.bounds, viewport, id);
        }
        for id in ["orbit-mode-board", "orbit-mode-graph"] {
            assert!(orbit_frame.ui_tree.find_by_test_id(id).is_none(), "{id}");
        }
        assert!(orbit_frame
            .paint_list
            .commands
            .iter()
            .any(|c| matches!(c, PaintCommand::Orbit25 { .. })));
        assert_eq!(
            orbit_frame.action_for_test_id("orbit-card-0"),
            Some(&roger_core::CardsAction::OpenDeckCard(0).into())
        );
    }

    #[test]
    fn renders_quick_entry_floating_pill_within_bounds() {
        let state = AppState::demo();
        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(600.0, 172.0);

        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::QuickEntry,
            0.0,
            Some("launcher-input"),
            None,
            1,
            &engine,
        );

        for id in [
            "roger-window",
            "quick-entry-pill",
            "launcher-input",
            "launcher-send",
        ] {
            let node = frame
                .ui_tree
                .find_by_test_id(id)
                .unwrap_or_else(|| panic!("missing quick-entry node '{id}'"));
            assert_in_viewport(node.bounds, viewport, id);
        }

        let pill = frame.ui_tree.find_by_test_id("quick-entry-pill").unwrap();
        assert!((pill.bounds.x - 20.0).abs() < 0.5);
        assert!((pill.bounds.y - 20.0).abs() < 0.5);
        assert!((pill.bounds.width - 560.0).abs() < 0.5);
        assert!((pill.bounds.height - 132.0).abs() < 0.5);
        assert!(frame.action_for_test_id("launcher-send").is_none());

        let mut typed_state = state.clone();
        typed_state.composer_text = "Fix checkout tax rounding".to_string();
        let typed_frame = render_view(
            &typed_state,
            &tokens,
            viewport,
            ViewMode::QuickEntry,
            0.0,
            Some("launcher-input"),
            None,
            1,
            &engine,
        );
        assert_eq!(
            typed_frame.action_for_test_id("launcher-send"),
            Some(&UiAction::SubmitComposer)
        );
    }

    #[test]
    fn c_abi_round_trips_request_and_frees_buffer() {
        assert_eq!(roger_views_abi_version(), HOT_VIEW_ABI_VERSION);
        roger_views_warmup();

        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.composer_text = "Run checks".to_string();
        state.now_ms = 180_000;
        state.features.canvas.orbit_turn = 1.25;
        state.features.canvas.orbit_parallax = [0.3, -0.2];
        state.features.canvas.orbit_events.nod = Some(9);
        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Light, AccentName::Amber, 4);
        let req = HotViewRenderRequest {
            snapshot_json: serde_json::to_string(&state).unwrap(),
            snapshot_key: 42,
            tokens: tokens.clone(),
            viewport: Size::new(1280.0, 820.0),
            mode: ViewMode::Main,
            time_sec: 2.0,
            now_ms: 180_000,
            orbit_parallax: [0.3, -0.2],
            focused_test_id: Some("launcher-input".to_string()),
            hovered_test_id: None,
            hot_reload_generation: 7,
            interaction_json: String::new(),
        };
        let req_bytes = serde_json::to_vec(&req).unwrap();

        let mut out_len: usize = 0;
        // SAFETY: `req_bytes` is a valid slice and `out_len` is a valid writable pointer.
        let out_ptr =
            unsafe { roger_views_render_json(req_bytes.as_ptr(), req_bytes.len(), &mut out_len) };
        assert!(!out_ptr.is_null());
        assert!(out_len > 0);

        // SAFETY: `roger_views_render_json` returned a valid non-null buffer of `out_len` bytes.
        let resp_bytes = unsafe { std::slice::from_raw_parts(out_ptr, out_len) };
        let resp: HotViewRenderResponse = serde_json::from_slice(resp_bytes).unwrap();
        assert!(resp.frame.ui_tree.find_by_test_id("titlebar").is_some());
        assert!(resp.frame.ui_tree.find_by_test_id("active-deck-card").is_some());
        assert!(resp.frame.ui_tree.find_by_test_id("launcher-send").is_some());
        assert!(resp
            .frame
            .interaction
            .motions
            .iter()
            .any(|t| t.key == "orbit-fx-9"));
        let first_orbit = resp
            .frame
            .paint_list
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::Orbit25 { scene, .. } => Some(scene),
                _ => None,
            })
            .expect("orbit backdrop present");
        assert!((first_orbit.turn - 1.25).abs() < 1e-4);
        assert_eq!(first_orbit.parallax, [0.3, -0.2]);
        assert_eq!(first_orbit.beat_tick, 1000);

        // SAFETY: `out_ptr` and `out_len` were allocated by `roger_views_render_json` above.
        unsafe {
            roger_views_free_buf(out_ptr, out_len);
        }

        let cached_req = HotViewRenderRequest {
            snapshot_json: String::new(),
            snapshot_key: 42,
            tokens: tokens.clone(),
            viewport: Size::new(1280.0, 820.0),
            mode: ViewMode::Main,
            time_sec: 2.5,
            now_ms: 180_540,
            orbit_parallax: [-0.4, 0.5],
            focused_test_id: Some("launcher-input".to_string()),
            hovered_test_id: None,
            hot_reload_generation: 7,
            interaction_json: String::new(),
        };
        let cached_bytes = serde_json::to_vec(&cached_req).unwrap();
        let mut cached_len: usize = 0;
        // SAFETY: `cached_bytes` is a valid slice and `cached_len` is a valid writable pointer.
        let cached_ptr = unsafe {
            roger_views_render_json(cached_bytes.as_ptr(), cached_bytes.len(), &mut cached_len)
        };
        assert!(!cached_ptr.is_null());
        assert!(cached_len > 0);
        // SAFETY: `roger_views_render_json` returned a valid non-null buffer of `cached_len` bytes.
        let cached_resp_bytes = unsafe { std::slice::from_raw_parts(cached_ptr, cached_len) };
        let cached_resp: HotViewRenderResponse = serde_json::from_slice(cached_resp_bytes).unwrap();
        assert!(cached_resp.frame.ui_tree.find_by_test_id("active-deck-card").is_some());
        let cached_orbit = cached_resp
            .frame
            .paint_list
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::Orbit25 { scene, .. } => Some(scene),
                _ => None,
            })
            .expect("cached orbit backdrop present");
        assert!((cached_orbit.turn - 1.25).abs() < 1e-4);
        assert_eq!(cached_orbit.parallax, [-0.4, 0.5]);
        assert_eq!(cached_orbit.beat_tick, 1003);
        // SAFETY: `cached_ptr` and `cached_len` were allocated by `roger_views_render_json` above.
        unsafe {
            roger_views_free_buf(cached_ptr, cached_len);
        }

        let miss_req = HotViewRenderRequest {
            snapshot_json: String::new(),
            snapshot_key: 999,
            tokens,
            viewport: Size::new(1280.0, 820.0),
            mode: ViewMode::Main,
            time_sec: 2.5,
            now_ms: 0,
            orbit_parallax: [0.0, 0.0],
            focused_test_id: None,
            hovered_test_id: None,
            hot_reload_generation: 7,
            interaction_json: String::new(),
        };
        let miss_bytes = serde_json::to_vec(&miss_req).unwrap();
        let mut miss_len: usize = 123;
        // SAFETY: `miss_bytes` is a valid slice and `miss_len` is a valid writable pointer.
        let miss_ptr = unsafe {
            roger_views_render_json(miss_bytes.as_ptr(), miss_bytes.len(), &mut miss_len)
        };
        assert!(miss_ptr.is_null());
        assert_eq!(miss_len, 0);

        let mut err_len: usize = 99;
        // SAFETY: null input pointer is explicitly handled by `roger_views_render_json`; `err_len` is valid.
        let null_ptr = unsafe { roger_views_render_json(std::ptr::null(), 0, &mut err_len) };
        assert!(null_ptr.is_null());
        assert_eq!(err_len, 0);
    }

    #[test]
    fn renders_empty_deck_and_status_toast_within_viewport() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Graphite);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        for card in state.deck_cards() {
            state.apply_action(UiAction::DismissDeckCard(card.id));
        }
        assert!(state.deck_cards().is_empty());
        assert!(state.status_toast.is_some());

        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );

        assert!(frame.ui_tree.find_by_test_id("active-deck-card").is_none());
        assert!(frame.ui_tree.find_by_test_id("deck-header").is_none());
        for id in ["toast-stack", "launcher-pill"] {
            let node = frame
                .ui_tree
                .find_by_test_id(id)
                .unwrap_or_else(|| panic!("missing node '{id}'"));
            assert_in_viewport(node.bounds, viewport, id);
        }
        assert!(!frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.label.contains("All caught up")));
    }

    #[test]
    fn renders_all_modals_drawers_inspector_and_discuss_within_viewport() {
        let mut state = AppState::demo();
        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        state.apply_action(UiAction::OpenSettings(roger_core::SettingsSection::General));
        for section in roger_core::SettingsSection::ALL {
            state.apply_action(UiAction::SelectSettingsSection(section));
            let tokens = bundle.resolve(state.theme, state.accent, 1);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                1,
                &engine,
            );
            let modal = frame.ui_tree.find_by_test_id("settings-modal").unwrap();
            assert_in_viewport(modal.bounds, viewport, section.id());
        }
        state.apply_action(UiAction::CloseOverlay);
        assert!(!state.settings_open);

        state.apply_action(UiAction::OpenSetup(roger_core::SetupStep::Engines));
        for step in [roger_core::SetupStep::Engines, roger_core::SetupStep::Models] {
            state.apply_action(UiAction::OpenSetup(step));
            let tokens = bundle.resolve(state.theme, state.accent, 1);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                1,
                &engine,
            );
            let modal = frame.ui_tree.find_by_test_id("setup-modal").unwrap();
            assert_in_viewport(modal.bounds, viewport, "setup-modal");
        }
        state.apply_action(UiAction::CloseOverlay);
        assert!(!state.setup_open);

        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        state.apply_action(UiAction::ToggleLinearPane);
        let lin = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert_in_viewport(lin.ui_tree.find_by_test_id("linear-pane").unwrap().bounds, viewport, "linear-pane");
        state.apply_action(UiAction::CloseOverlay);

        state.apply_action(UiAction::ToggleSlackPanel);
        let slk = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert_in_viewport(slk.ui_tree.find_by_test_id("slack-panel").unwrap().bounds, viewport, "slack-panel");
        state.apply_action(UiAction::CloseOverlay);

        state.apply_action(UiAction::ToggleRepoPopover);
        let rep = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert_in_viewport(rep.ui_tree.find_by_test_id("repo-popover").unwrap().bounds, viewport, "repo-popover");
        state.apply_action(UiAction::SelectProject(Some("Pixel Fruit Shop".to_string())));
        assert!(!state.repo_popover_open);

        state.apply_action(UiAction::SetThreadsDockView(roger_core::ThreadsDockView::History));
        let hist = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert_in_viewport(hist.ui_tree.find_by_test_id("threads-history-card").unwrap().bounds, viewport, "threads-history-card");
        state.apply_action(UiAction::SetThreadsDockView(roger_core::ThreadsDockView::Recent));

        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(0));
        state.apply_action(UiAction::ToggleDecisionDiscuss);
        state.apply_action(UiAction::AskDiscussPrompt("Compare the main trade-offs between these options".to_string()));
        let disc = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert_in_viewport(disc.ui_tree.find_by_test_id("decision-discuss-pane").unwrap().bounds, viewport, "decision-discuss-pane");
        state.apply_action(UiAction::CloseOverlay);

        state.apply_action(UiAction::OpenInspector {
            task_id: "otask_pfs_5".to_string(),
            tab: roger_core::InspectorTab::Activity,
        });
        for tab in [
            roger_core::InspectorTab::Activity,
            roger_core::InspectorTab::Diff,
            roger_core::InspectorTab::Impact,
            roger_core::InspectorTab::ReviewGuide,
        ] {
            state.apply_action(UiAction::SelectInspectorTab(tab));
            let insp = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
            assert_in_viewport(insp.ui_tree.find_by_test_id("thread-inspector").unwrap().bounds, viewport, "thread-inspector");
        }
        state.apply_action(UiAction::CloseOverlay);
        assert!(state.inspector_task_id.is_none());
    }

    #[test]
    fn split_brain_running_task_renders_under_working_group() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.tasks = vec![roger_protocol::OrchTask {
            id: "otask_split".to_string(),
            ticket_number: 21,
            title: "Split-brain plan".to_string(),
            status: roger_protocol::OrchTaskStatus::Running,
            work_stage: "plan".to_string(),
            ..roger_protocol::OrchTask::default()
        }];
        state.decisions = vec![roger_protocol::OrchDecision {
            id: "d_stale".to_string(),
            task_id: "otask_split".to_string(),
            kind: "plan".to_string(),
            status: "pending".to_string(),
            ..roger_protocol::OrchDecision::default()
        }];

        let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );

        assert!(frame.ui_tree.find_by_test_id("dock-section-working").is_some());
        assert!(frame.ui_tree.find_by_test_id("dock-section-plan").is_none());
        assert!(state.deck_cards().is_empty());
    }

    #[test]
    fn renders_repoless_research_controls_and_source_chips() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.canvas_mode = CanvasMode::Cards;
        state.projects = vec![roger_protocol::Project {
            id: "proj_rust".to_string(),
            name: "roger-rust".to_string(),
            ticket_prefix: "RR".to_string(),
            color: "#6366f1".to_string(),
            ..roger_protocol::Project::default()
        }];
        state.tasks = vec![
            roger_protocol::OrchTask {
                id: "otask_research".to_string(),
                ticket_number: 1,
                title: "Research native GPU UIs".to_string(),
                status: roger_protocol::OrchTaskStatus::Completed,
                project_id: None,
                work_stage: "research".to_string(),
                work_key: Some("RES-1".to_string()),
                latest_summary: "Evaluated Metal vs wgpu trade-offs.".to_string(),
                suggested_actions: vec![roger_protocol::OrchSuggestedAction {
                    id: "sact_port".to_string(),
                    label: "Port renderer".to_string(),
                    prompt: "Implement parity".to_string(),
                    kind: "plan".to_string(),
                    project_id: Some("proj_rust".to_string()),
                    ..roger_protocol::OrchSuggestedAction::default()
                }],
                ..roger_protocol::OrchTask::default()
            },
            roger_protocol::OrchTask {
                id: "otask_followup".to_string(),
                ticket_number: 2,
                title: "Port renderer to roger-rust".to_string(),
                status: roger_protocol::OrchTaskStatus::Running,
                project_id: Some("proj_rust".to_string()),
                work_stage: "plan".to_string(),
                source_task_ids: vec!["otask_research".to_string()],
                ..roger_protocol::OrchTask::default()
            },
        ];

        let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        // Launcher repo popover includes "No repo (Research)"
        state.apply_action(UiAction::ToggleRepoPopover);
        let popover_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        assert!(popover_frame
            .ui_tree
            .find_by_test_id("repo-opt-no-repo")
            .is_some());
        state.apply_action(UiAction::SelectProject(Some(
            roger_protocol::NO_REPO_PROJECT_ID.to_string(),
        )));

        let audit_frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        let repo_chip = audit_frame.ui_tree.find_by_test_id("repo-chip").unwrap();
        assert_eq!(repo_chip.label, "No repo");
        assert!(audit_frame
            .ui_tree
            .find_by_test_id("audit-target-repo-row")
            .is_some());
        assert!(audit_frame
            .ui_tree
            .find_by_test_id("audit-target-repo-chip")
            .is_some());

        // Inspector on repo-less task hides git-only tabs and offers Action in repo
        state.apply_action(UiAction::OpenInspector {
            task_id: "otask_research".to_string(),
            tab: roger_core::InspectorTab::Activity,
        });
        let insp_research = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        assert!(insp_research
            .ui_tree
            .find_by_test_id("inspector-tab-diff")
            .is_none());
        assert!(insp_research
            .ui_tree
            .find_by_test_id("inspector-tab-impact")
            .is_none());
        assert!(insp_research
            .ui_tree
            .find_by_test_id("inspector-tab-guide")
            .is_none());
        assert!(insp_research
            .ui_tree
            .find_by_test_id("inspector-action-in-repo-btn")
            .is_some());

        // Inspector on handed-off task shows clickable From <ref> chip and git tabs
        state.apply_action(UiAction::OpenInspector {
            task_id: "otask_followup".to_string(),
            tab: roger_core::InspectorTab::Activity,
        });
        let insp_followup = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        );
        let src_chip = insp_followup
            .ui_tree
            .find_by_test_id("inspector-source-chip-otask_research")
            .unwrap();
        assert_eq!(src_chip.label, "From RES-1");
        assert!(insp_followup
            .ui_tree
            .find_by_test_id("inspector-tab-diff")
            .is_some());
        assert_eq!(
            insp_followup.action_for_test_id("inspector-source-chip-otask_research"),
            Some(&UiAction::OpenInspector {
                task_id: "otask_research".to_string(),
                tab: roger_core::InspectorTab::Activity,
            })
        );
    }

    #[test]
    fn renders_dev_backend_error_pill_and_toast_within_viewport() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        // Hidden when disabled or clean.
        let clean_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert!(clean_frame.ui_tree.find_by_test_id("dev-backend-pill").is_none());

        state.dev_backend_status = roger_core::DevBackendStatus {
            enabled: true,
            state: roger_core::DevBackendState::Clean,
            ..Default::default()
        };
        let clean_enabled = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert!(clean_enabled.ui_tree.find_by_test_id("dev-backend-pill").is_none());

        // Error state renders red Backend build failed pill + clickable retry + error toast.
        let build_err = "error[E0599]: no variant named `SiteShowcase`";
        state.apply_dev_backend_reload_result(
            false,
            Some(build_err.to_string()),
            0,
            Some(roger_core::DevBackendStatus {
                enabled: true,
                state: roger_core::DevBackendState::Error,
                changed_files: vec!["src/creator/video/mod.rs".to_string()],
                error: Some(build_err.to_string()),
                ..Default::default()
            }),
        );
        let err_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let pill = err_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing dev-backend-pill");
        assert_in_viewport(pill.bounds, viewport, "dev-backend-pill");
        assert!(!pill.disabled);
        assert!(pill.label.contains("Backend build failed"));
        assert!(pill.label.contains(build_err));
        let hit = err_frame
            .hit_regions
            .iter()
            .find(|h| h.test_id.as_deref() == Some("dev-backend-pill"))
            .expect("missing hit region for dev-backend-pill");
        assert_eq!(hit.action, Some(UiAction::ReloadDevBackend));

        let toast = err_frame
            .ui_tree
            .nodes
            .iter()
            .find(|node| {
                let id = node.test_id.as_deref().unwrap_or_default();
                id.starts_with("toast-") && id.ends_with("-message") && node.label == build_err
            })
            .expect("missing the build error toast");
        assert_in_viewport(toast.bounds, viewport, "toast");

        state.dev_backend_status.state = roger_core::DevBackendState::Building;
        let building_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let building_pill = building_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing building dev-backend-pill");
        assert!(!building_pill.disabled);
        assert!(building_pill.label.contains("Building backend…"));
        assert_eq!(
            building_frame.action_for_test_id("dev-backend-pill"),
            Some(&UiAction::ToggleDevAutoSync)
        );

        state.dev_backend_status.state = roger_core::DevBackendState::Reloading;
        let reloading_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let reloading_pill = reloading_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing reloading dev-backend-pill");
        assert!(reloading_pill.disabled);
        assert!(reloading_pill.label.contains("Reloading backend…"));
        assert!(reloading_frame
            .hit_regions
            .iter()
            .all(|h| h.test_id.as_deref() != Some("dev-backend-pill") || h.action.is_none()));
    }

    #[test]
    fn renders_dev_auto_sync_pill_states_and_actions() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 820.0);

        state.dev_backend_status = roger_core::DevBackendStatus {
            enabled: true,
            auto_sync_enabled: true,
            target: roger_core::DevBuildTarget::App,
            state: roger_core::DevBackendState::WaitingSafePoint,
            waiting_reason: Some("Waiting for active edit".to_string()),
            ..Default::default()
        };
        let waiting_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let waiting_pill = waiting_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing waiting dev-backend-pill");
        assert!(!waiting_pill.disabled);
        assert!(waiting_pill.label.contains("Restarting when idle…"));
        assert_eq!(
            waiting_frame.action_for_test_id("dev-backend-pill"),
            Some(&UiAction::ReloadDevBackend)
        );

        state.dev_backend_status = roger_core::DevBackendStatus {
            enabled: true,
            auto_sync_enabled: false,
            state: roger_core::DevBackendState::Clean,
            ..Default::default()
        };
        let paused_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let paused_pill = paused_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing paused dev-backend-pill");
        assert!(!paused_pill.disabled);
        assert!(paused_pill.label.contains("Auto-sync paused"));
        assert_eq!(
            paused_frame.action_for_test_id("dev-backend-pill"),
            Some(&UiAction::ToggleDevAutoSync)
        );

        state.dev_backend_status = roger_core::DevBackendStatus {
            enabled: true,
            auto_sync_enabled: true,
            target: roger_core::DevBuildTarget::App,
            state: roger_core::DevBackendState::Building,
            ..Default::default()
        };
        let building_frame = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        let building_pill = building_frame
            .ui_tree
            .find_by_test_id("dev-backend-pill")
            .expect("missing building dev-backend-pill");
        assert!(!building_pill.disabled);
        assert!(building_pill.label.contains("Building app…"));
        assert_eq!(
            building_frame.action_for_test_id("dev-backend-pill"),
            Some(&UiAction::ToggleDevAutoSync)
        );
    }

    #[test]
    fn an_empty_live_app_invents_no_threads_or_repos() {
        let state = AppState::empty_live("http://127.0.0.1:1", false);
        let fonts = FontEngine::new();
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &fonts,
        );
        let bots = frame.paint_list.commands.iter().find_map(|c| match c {
            PaintCommand::Orbit25 { scene, .. } => Some(scene.bots.len()),
            _ => None,
        });
        assert_eq!(bots, Some(0));
        assert!(format!("{:?}", frame.ui_tree).contains("Indexed · 0 repos"));
    }

    #[test]
    fn orbit_repos_popover_follows_orbit_created_at_order_and_planet_index() {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.canvas_mode = CanvasMode::Orbit25;
        state.repos_popover_open = true;
        let project = |id: &str, name: &str, created_at: &str| roger_protocol::Project {
            id: id.into(),
            name: name.into(),
            path: format!("/tmp/{name}"),
            color: "#5e6ad2".into(),
            created_at: created_at.into(),
            ..Default::default()
        };
        state.projects = vec![
            project("p_late", "z-late", "2026-01-03T00:00:00Z"),
            project("p_early", "a-early", "2026-01-01T00:00:00Z"),
            project("p_mid", "m-mid", "2026-01-02T00:00:00Z"),
        ];
        let world = state.orbit_world();
        let fonts = FontEngine::new();
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1440.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &fonts,
        );
        let names: Vec<String> = (0..3)
            .map(|i| {
                frame
                    .ui_tree
                    .find_by_test_id(&format!("indexed-repo-{i}"))
                    .unwrap()
                    .label
                    .clone()
            })
            .collect();
        assert_eq!(names, vec!["a-early", "m-mid", "z-late"]);
        for (row, id) in ["p_early", "p_mid", "p_late"].iter().enumerate() {
            let expected = world.planets.iter().position(|p| p.id == *id);
            assert_eq!(
                frame.action_for_test_id(&format!("indexed-repo-{row}")),
                Some(&UiAction::FocusOrbitPlanet(expected))
            );
        }
    }

    #[test]
    fn inspector_overlay_declares_100ms_fade_motion() {
        let mut state = AppState::demo();
        let task_id = state.tasks[0].id.clone();
        state.inspector_task_id = Some(task_id);
        let fonts = FontEngine::new();
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1440.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &fonts,
        );
        let fade = frame
            .interaction
            .motions
            .iter()
            .find(|m| m.key == "inspector-open")
            .expect("missing inspector-open fade motion");
        assert_eq!(fade.ms, 100);
        assert_eq!(fade.from, 0.0);
        assert_eq!(fade.target, 1.0);
    }

    #[test]
    fn markdown_issue_key_renders_inline_status_pill_and_title_shows_accent_key() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.connection = roger_state::ConnectionStatus::Connected;
        state.features.linear.workspace = Some(roger_protocol::LinearWorkspace {
            url_key: "acme".into(),
            team_keys: vec!["RETD".into()],
        });
        state.linear_issues.push(roger_protocol::LinearAssignedIssue {
            id: "iss_28".into(),
            identifier: "RETD-28".into(),
            title: "Plan the late fee".into(),
            state: roger_protocol::LinearIssueState {
                name: "In Progress".into(),
                state_type: "started".into(),
                ..Default::default()
            },
            url: "https://linear.app/acme/issue/RETD-28".into(),
            ..Default::default()
        });
        let cards = state.deck_cards();
        let idx = cards
            .iter()
            .position(|c| c.kind == roger_state::DeckCardKind::Plan)
            .expect("demo plan card");
        state.selected_deck_index = idx;
        let active = cards[idx].clone();
        if let Some(task) = state.tasks.iter_mut().find(|t| t.id == active.task_id) {
            task.title = "Fix RETD-28 flow".into();
        }
        if let Some(dec_id) = active.decision_id.as_deref() {
            if let Some(decision) = state.decisions.iter_mut().find(|d| d.id == dec_id) {
                decision.title = "Review RETD-28 plan".into();
                decision.summary = "Depends on RETD-28 before launch.".into();
            }
        }
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1440.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );

        let mut saw_pill = false;
        let mut saw_accent_title = false;
        let mut debug_spans = Vec::new();
        for cmd in &frame.paint_list.commands {
            if let roger_core::PaintCommand::RichText { text, .. } = cmd {
                for span in &text.spans {
                    if span.text.contains("RETD-28") {
                        debug_spans.push((span.text.clone(), span.pill.is_some(), span.color == tokens.accent_text));
                    }
                    if span.text == "RETD-28" {
                        if let Some(pill) = span.pill.as_ref() {
                            assert_eq!(pill.suffix, "In progress");
                            assert!(matches!(
                                pill.lead,
                                Some(roger_core::PillLead::Icon {
                                    kind: roger_core::IconKind::TicketInProgress,
                                    ..
                                })
                            ));
                            saw_pill = true;
                        } else if span.color == tokens.accent_text {
                            saw_accent_title = true;
                        }
                    }
                }
            }
        }
        assert!(saw_pill, "markdown issue key should render as inline status pill; active={:?} spans={:?}", active.kind, debug_spans);
        assert!(
            saw_accent_title,
            "title containing issue key should render key in accent"
        );
    }

    #[test]
    fn dock_section_chevron_rotates_over_100ms_and_jumps_when_reduced() {
        let mut state = AppState::demo();
        state.threads_dock_expanded = true;
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1440.0, 900.0);

        let chevron_rotation = |frame: &FrameOutput, section_id: &str| -> f32 {
            let bounds = frame
                .ui_tree
                .find_by_test_id(section_id)
                .expect("section header")
                .bounds;
            frame
                .paint_list
                .commands
                .iter()
                .find_map(|c| match c {
                    PaintCommand::Icon {
                        icon: roger_core::IconKind::ChevronDown,
                        bounds: ib,
                        rotation,
                        ..
                    } if ib.x >= bounds.x
                        && ib.x <= bounds.right()
                        && ib.y >= bounds.y
                        && ib.y <= bounds.bottom() =>
                    {
                        Some(*rotation)
                    }
                    _ => None,
                })
                .expect("section chevron icon")
        };

        let mut ui = roger_kit::Interaction::default();
        let frame0 = ui
            .settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    &state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    0.0,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap();
        let section_id = frame0
            .ui_tree
            .nodes
            .iter()
            .find_map(|n| {
                n.test_id
                    .as_deref()
                    .filter(|id| id.starts_with("dock-section-"))
                    .map(str::to_string)
            })
            .expect("dock section");
        let section_key = section_id.strip_prefix("dock-section-").unwrap().to_string();
        assert!((chevron_rotation(&frame0, &section_id) - 0.0).abs() < 1e-4);

        state.apply_action(roger_core::DockAction::ToggleSection(section_key.clone()).into());
        let _ = ui
            .settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    &state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    0.0,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap();

        ui.advance(0.05);
        let frame_mid = ui
            .settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    &state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    0.05,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap();
        let mid_rot = chevron_rotation(&frame_mid, &section_id);
        assert!(
            mid_rot < -0.1 && mid_rot > -std::f32::consts::FRAC_PI_2 + 0.05,
            "expected mid-flight rotation, got {mid_rot}"
        );

        ui.advance(0.15);
        let frame_end = ui
            .settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    &state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    0.15,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap();
        assert!(
            (chevron_rotation(&frame_end, &section_id) + std::f32::consts::FRAC_PI_2).abs() < 1e-4
        );

        ui.motion.reduced = true;
        state.apply_action(roger_core::DockAction::ToggleSection(section_key).into());
        let frame_reduced = ui
            .settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    &state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    0.15,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap();
        assert!((chevron_rotation(&frame_reduced, &section_id) - 0.0).abs() < 1e-4);
    }

    #[test]
    fn search_modal_list_height_animates_over_180ms_without_clipping() {
        let mut state = AppState::demo();
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1440.0, 900.0);
        let mut ui = roger_kit::Interaction::default();

        let render_at = |state: &AppState, ui: &mut roger_kit::Interaction, t: f64| -> FrameOutput {
            ui.settle(&tokens, |u| {
                Ok::<_, ()>(render_view_with(
                    state,
                    &tokens,
                    viewport,
                    ViewMode::Main,
                    t as f32,
                    u,
                    0,
                    &engine,
                ))
            })
            .unwrap()
        };

        state.apply_action(roger_core::ShellAction::OpenSearch.into());
        let _ = render_at(&state, &mut ui, 0.0);
        let initial_target = ui.motion.value("search:list-height", -1.0);
        assert!(initial_target > 250.0, "expected full search list, got {initial_target}");
        ui.advance(0.05);
        let _ = render_at(&state, &mut ui, 0.05);
        assert!(
            (ui.motion.value("search:list-height", -1.0) - initial_target).abs() < 0.01,
            "opening search must not animate list height"
        );
        ui.advance(0.30);
        let open_frame = render_at(&state, &mut ui, 0.30);
        let full_h = open_frame
            .ui_tree
            .find_by_test_id("search-results")
            .expect("search results")
            .bounds
            .height;

        state.apply_action(roger_core::UiAction::InputChanged {
            id: "search-input".into(),
            text: "Settings".into(),
        });
        let _ = render_at(&state, &mut ui, 0.30);
        ui.advance(0.35);
        let mid_frame = render_at(&state, &mut ui, 0.35);
        let mid_h = mid_frame
            .ui_tree
            .find_by_test_id("search-results")
            .unwrap()
            .bounds
            .height;

        ui.advance(0.60);
        let settled_frame = render_at(&state, &mut ui, 0.60);
        let settled_list = settled_frame
            .ui_tree
            .find_by_test_id("search-results")
            .unwrap();
        let short_h = settled_list.bounds.height;
        assert!(short_h > 40.0 && short_h < full_h - 40.0, "expected shorter list, got {short_h} vs {full_h}");
        assert!(
            mid_h < full_h - 5.0 && mid_h > short_h + 5.0,
            "expected mid-flight height between {short_h} and {full_h}, got {mid_h}"
        );
        let hit_count = state
            .features
            .shell
            .search
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .map(|g| g.hits.len())
            .sum::<usize>();
        assert!(hit_count > 0);
        for i in 0..hit_count {
            let hit = settled_frame
                .ui_tree
                .find_by_test_id(&format!("search-hit-{i}"))
                .expect("hit row");
            assert!(
                hit.bounds.bottom() <= settled_list.bounds.bottom() + 0.5,
                "hit {i} bottom {} clipped past list bottom {}",
                hit.bounds.bottom(),
                settled_list.bounds.bottom()
            );
        }

        state.apply_action(roger_core::UiAction::InputChanged {
            id: "search-input".into(),
            text: "zzzz-no-match-xyz".into(),
        });
        let _ = render_at(&state, &mut ui, 0.60);
        ui.advance(0.65);
        let empty_mid = render_at(&state, &mut ui, 0.65);
        let empty_mid_h = empty_mid
            .ui_tree
            .find_by_test_id("search-results")
            .unwrap()
            .bounds
            .height;
        assert!(empty_mid_h > 1.0 && empty_mid_h < short_h);
        assert!(empty_mid.ui_tree.find_by_test_id("search-empty").is_some());

        ui.advance(0.90);
        let empty_end = render_at(&state, &mut ui, 0.90);
        let empty_end_h = empty_end
            .ui_tree
            .find_by_test_id("search-results")
            .unwrap()
            .bounds
            .height;
        assert!(empty_end_h < 0.5, "expected collapsed list when empty, got {empty_end_h}");

        ui.motion.reduced = true;
        state.apply_action(roger_core::UiAction::InputChanged {
            id: "search-input".into(),
            text: "Settings".into(),
        });
        let reduced_frame = render_at(&state, &mut ui, 0.90);
        let reduced_h = reduced_frame
            .ui_tree
            .find_by_test_id("search-results")
            .unwrap()
            .bounds
            .height;
        assert!((reduced_h - short_h).abs() < 1.0, "reduced motion must jump to {short_h}, got {reduced_h}");
    }

    #[test]
    fn bottom_left_settings_and_models_show_active_pressed_background_only() {
        let state = AppState::demo();
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1440.0, 900.0);

        let bg_of = |ui: &roger_kit::Interaction, id: &str| -> Option<roger_core::Color> {
            let frame = render_view_with(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                ui,
                0,
                &engine,
            );
            let bounds = frame.ui_tree.find_by_test_id(id).expect("button").bounds;
            frame.paint_list.commands.iter().find_map(|c| match c {
                PaintCommand::Rect {
                    bounds: rb, fill, ..
                } if (rb.x - bounds.x).abs() < 0.5
                    && (rb.y - bounds.y).abs() < 0.5
                    && (rb.width - bounds.width).abs() < 0.5
                    && (rb.height - bounds.height).abs() < 0.5 =>
                {
                    Some(*fill)
                }
                _ => None,
            })
        };

        for id in ["open-settings-btn", "open-models-btn"] {
            let rest_ui = roger_kit::Interaction::with_focus(None, None);
            assert_eq!(bg_of(&rest_ui, id), None);

            let hover_ui = roger_kit::Interaction::with_focus(None, Some(id));
            assert_eq!(bg_of(&hover_ui, id), Some(tokens.sidebar_row_hover));

            let mut press_ui = roger_kit::Interaction::with_focus(None, Some(id));
            press_ui.pressed_test_id = Some(id.to_string());
            assert_eq!(bg_of(&press_ui, id), Some(tokens.bg_selected));
        }

        let hover_other = roger_kit::Interaction::with_focus(None, Some("dock-collapse-btn"));
        let mut press_other = roger_kit::Interaction::with_focus(None, Some("dock-collapse-btn"));
        press_other.pressed_test_id = Some("dock-collapse-btn".to_string());
        assert_eq!(
            bg_of(&hover_other, "dock-collapse-btn"),
            bg_of(&press_other, "dock-collapse-btn")
        );
    }

    #[test]
    fn empty_state_launcher_keeps_project_picker_to_add_first_project() {
        let mut state = AppState::empty_live("http://127.0.0.1:48322", false);
        state.apply_bootstrap(roger_protocol::StateSnapshotBundle::default());
        assert!(state.projects.is_empty());

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1440.0, 900.0);

        let initial = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert!(
            initial.ui_tree.find_by_test_id("repo-chip").is_some(),
            "repo-chip should remain visible with no projects so users can add their first project"
        );

        state.apply_action(UiAction::ToggleRepoPopover);
        let opened = render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
        assert!(
            opened.ui_tree.find_by_test_id("repo-add-project").is_some(),
            "opening repo-chip with no projects should offer Add project"
        );
    }

    #[test]
    fn thread_inspector_header_leaves_clearance_for_window_traffic_lights() {
        let mut state = AppState::demo();
        let task_id = state.tasks[0].id.clone();
        state.apply_action(UiAction::OpenInspector {
            task_id,
            tab: roger_core::InspectorTab::Activity,
        });

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        for viewport in [Size::new(1440.0, 900.0), Size::new(1100.0, 760.0)] {
            let frame =
                render_view(&state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 1, &engine);
            let switcher = frame
                .ui_tree
                .find_by_test_id("inspector-thread-switcher")
                .expect("inspector thread switcher");
            assert!(
                switcher.bounds.x >= 88.0,
                "inspector-thread-switcher at x={} overlaps macOS traffic lights (viewport={}x{})",
                switcher.bounds.x,
                viewport.width,
                viewport.height
            );
            let close = frame
                .ui_tree
                .find_by_test_id("inspector-close")
                .expect("inspector close button");
            assert_in_viewport(close.bounds, viewport, "inspector-close");
        }
    }

    #[test]
    fn orbit_card_strip_stays_clear_of_right_dock_and_slack_at_1100x760() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();

        let wide = Size::new(1440.0, 900.0);
        let wide_frame =
            render_view(&state, &tokens, wide, ViewMode::Main, 0.0, None, None, 1, &engine);
        let wide_strip = wide_frame
            .ui_tree
            .find_by_test_id("orbit-card-strip")
            .expect("wide strip")
            .bounds;
        let wide_slack = wide_frame
            .ui_tree
            .find_by_test_id("slack-panel")
            .expect("wide slack")
            .bounds;
        assert!(
            wide_strip.right() <= wide_slack.x,
            "1440x900 strip right {} overlaps slack x {}",
            wide_strip.right(),
            wide_slack.x
        );
        assert!(
            ((wide_strip.x + wide_strip.right()) * 0.5 - wide.width * 0.5).abs() < 1.0,
            "1440x900 strip should stay centered, got {}..{}",
            wide_strip.x,
            wide_strip.right()
        );

        let narrow = Size::new(1100.0, 760.0);
        let collapsed_frame =
            render_view(&state, &tokens, narrow, ViewMode::Main, 0.0, None, None, 1, &engine);
        let strip = collapsed_frame
            .ui_tree
            .find_by_test_id("orbit-card-strip")
            .expect("narrow strip")
            .bounds;
        let dock = collapsed_frame
            .ui_tree
            .find_by_test_id("threads-sidebar")
            .expect("narrow dock")
            .bounds;
        assert!(
            strip.right() <= dock.x,
            "1100x760 strip right {} overlaps threads-sidebar x {}",
            strip.right(),
            dock.x
        );

        state.apply_action(UiAction::ToggleSlackPanel);
        let slack_frame =
            render_view(&state, &tokens, narrow, ViewMode::Main, 0.0, None, None, 1, &engine);
        let strip = slack_frame
            .ui_tree
            .find_by_test_id("orbit-card-strip")
            .expect("narrow strip with slack")
            .bounds;
        let slack = slack_frame
            .ui_tree
            .find_by_test_id("slack-panel")
            .expect("narrow slack panel")
            .bounds;
        assert!(
            strip.right() <= slack.x,
            "1100x760 strip right {} overlaps slack-panel x {}",
            strip.right(),
            slack.x
        );
    }

    #[test]
    fn renders_decision_card_question_markdown_code_blocks_and_inline_code() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(0));

        let cards = state.deck_cards();
        let active = cards
            .iter()
            .find(|c| c.kind == roger_state::DeckCardKind::Decision)
            .expect("demo decision card")
            .clone();
        let dec_id = active.decision_id.as_deref().expect("decision id");
        let decision = state
            .decisions
            .iter_mut()
            .find(|d| d.id == dec_id)
            .expect("decision");
        decision.title = "Run sudo command to dump unlinked lifehub.db from PID 2785".into();
        decision.question = concat!(
            "Run this one-line command in a terminal on the Mac Mini (do not stop PID 2785), then choose an option below:\n\n",
            "```bash\n",
            "sudo /opt/homebrew/bin/python3 -c 'import sys; sys.remote_exec(2785, \"/tmp/dump_lifehub.py\")' && curl -s http://127.0.0.1:8787/health\n",
            "```\n\n",
            "It triggers Python 3.15's read-only dump inside `PID 2785` (`pread` on FD 7 / inode `271746633` -> `/Users/leon/projects/life-recovery/lifehub.db`, plus in-memory `vapid.json` if loaded) and prints `manifest.json`."
        ).into();
        decision.questions.clear();

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let viewport = Size::new(1320.0, 900.0);
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.5,
            None,
            None,
            1,
            &engine,
        );

        let mut mono_chips = Vec::new();
        let mut saw_code_block_line = false;
        for cmd in &frame.paint_list.commands {
            match cmd {
                roger_core::PaintCommand::Text { text, .. } => {
                    assert!(
                        !text.contains("```") && !text.contains("`pread`"),
                        "unexpected raw markdown backticks in Text: {text:?}"
                    );
                }
                roger_core::PaintCommand::RichText { text, .. } => {
                    for span in &text.spans {
                        assert!(
                            !span.text.contains("```") && !span.text.contains("`pread`"),
                            "unexpected raw markdown backticks in RichText span: {:?}",
                            span.text
                        );
                        if span.font == roger_core::FontKind::Mono && span.chip.is_some() {
                            mono_chips.push(span.text.clone());
                        }
                        if span.font == roger_core::FontKind::Mono
                            && span.chip.is_none()
                            && span.text.contains("remote_exec")
                        {
                            saw_code_block_line = true;
                        }
                    }
                }
                _ => {}
            }
        }

        for expected in [
            "PID 2785",
            "pread",
            "271746633",
            "/Users/leon/projects/life-recovery/lifehub.db",
            "vapid.json",
            "manifest.json",
        ] {
            assert!(
                mono_chips.iter().any(|chip| chip == expected),
                "expected inline code chip {expected:?}, got {mono_chips:?}"
            );
        }
        assert!(
            saw_code_block_line,
            "expected fenced bash code block to render monospace code spans"
        );
        assert!(
            frame
                .ui_tree
                .find_by_test_id(&format!("decision-question-{dec_id}/1/view"))
                .is_some(),
            "expected fenced code block view in decision question markdown"
        );
    }
}
