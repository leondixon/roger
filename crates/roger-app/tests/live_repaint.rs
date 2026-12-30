use roger_core::{
    CanvasMode, FrameOutput, LiveMotion, PaintCommand, PixelSpriteKind, Size,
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
fn live_marks_on_and_beside_an_open_card_move_in_place() {
    let mut state = busy();
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let spinners = |frame: &FrameOutput| {
        let live = frame.interaction.live.iter();
        live.filter(|l| matches!(l.motion, LiveMotion::Arc { .. })).count()
    };
    let beside = spinners(&frame_at(&state, 10.0));
    state.apply_action(UiAction::OpenThreadCard("busy".into()));
    let frame = repaints_like_a_layout(&state);
    assert_eq!(spinners(&frame), beside + 1, "the card's own status spins");
}
