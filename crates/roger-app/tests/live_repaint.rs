use roger_core::{
    CanvasMode, FrameOutput, InspectorTab, LiveMotion, PaintCommand, PixelSpriteKind, Size,
    UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::{OrchTask, OrchTaskStatus};
use roger_state::AppState;
use roger_text::FontEngine;
use roger_tokens::TokenStore;

fn frame_at(state: &AppState, now: f64) -> FrameOutput {
    let tokens = TokenStore::embedded().resolve(state.theme, state.accent);
    let fonts = FontEngine::new();
    let mut ui = Interaction::default();
    ui.advance(now);
    let size = Size::new(1440.0, 900.0);
    roger_views::render_view_with(state, &tokens, size, ViewMode::Main, 1.0, &ui, 1, &fonts)
}

fn busy() -> AppState {
    let mut state = AppState::demo();
    let project_id = state.projects.first().map(|p| p.id.clone());
    let task = |id: &str, status, merge_queued| OrchTask {
        id: id.into(),
        title: format!("Reconcile {id}"),
        project_id: project_id.clone(),
        status,
        merge_queued,
        ..OrchTask::default()
    };
    state.tasks.push(task("busy", OrchTaskStatus::Running, false));
    state
        .tasks
        .push(task("merging", OrchTaskStatus::ReadyToShip, true));
    state
}

fn has(frame: &FrameOutput, wanted: impl Fn(&LiveMotion) -> bool) -> bool {
    frame.interaction.live.iter().any(|l| wanted(&l.motion))
}

fn repaints_like_a_layout(state: &AppState) -> FrameOutput {
    let mut frame = frame_at(state, 10.0);
    for now in [10.08, 10.7, 13.3] {
        let laid_out = frame_at(state, now);
        assert_ne!(frame.paint_list, laid_out.paint_list, "nothing moved by {now}");
        frame.repaint_live(now as f32);
        frame.repaint_robots(now as f32);
        assert_eq!(frame.paint_list, laid_out.paint_list, "at {now}");
    }
    frame
}

#[test]
fn live_marks_move_in_place_exactly_as_a_new_layout_would_draw_them() {
    let mut state = busy();
    for mode in [CanvasMode::Orbit25, CanvasMode::Cards] {
        state.apply_action(UiAction::SetCanvasMode(mode));
        let frame = repaints_like_a_layout(&state);
        assert!(has(&frame, |m| matches!(m, LiveMotion::Arc { .. })));
        assert!(frame.paint_list.commands.iter().any(|c| matches!(
            c,
            PaintCommand::PixelArt {
                sprite: PixelSpriteKind::CrewSprite { .. },
                ..
            }
        )));
    }
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
    assert!(has(&frame_at(&state, 1.0), |m| matches!(m, LiveMotion::Pulse(_))));
}

#[test]
fn live_marks_in_an_open_thread_move_in_place() {
    let mut state = busy();
    state.apply_action(UiAction::OpenInspector {
        task_id: "busy".into(),
        tab: InspectorTab::Activity,
    });
    let mut summary = state
        .features
        .inspector
        .summaries
        .values()
        .next()
        .cloned()
        .unwrap_or_default();
    summary.steps = vec![serde_json::from_value(serde_json::json!({
        "id": "s1", "title": "Read the ledger", "status": "in_progress"
    }))
    .unwrap()];
    state.features.inspector.summaries.insert("busy".into(), summary);
    let frame = repaints_like_a_layout(&state);
    assert!(has(&frame, |m| matches!(m, LiveMotion::Pulse(_))));
}
