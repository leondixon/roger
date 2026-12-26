use crate::{AppState, BackendEffect};
use roger_core::{CanvasAction, DragEvent, DragPhase};
use roger_protocol::{RepoActivityResponse, TaskCommand};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasState {
    pub repo_activity: Option<RepoActivityResponse>,
    #[serde(skip)]
    pub orbit_turn: f32,
    #[serde(skip)]
    orbit_drag: Option<(i32, f32)>,
    #[serde(skip)]
    pub(crate) window_height: f32,
}

pub const ORBIT_DRAG: &str = "orbit-";
const TURN_PER_PX: f32 = 0.004;
const TITLEBAR_HEIGHT: f32 = 50.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 820.0;

impl AppState {
    pub(crate) fn turn_orbit(&mut self, event: &DragEvent) {
        let canvas = &mut self.features.canvas;
        if event.phase == DragPhase::Start {
            let height = match canvas.window_height {
                height if height > 0.0 => height,
                _ => DEFAULT_WINDOW_HEIGHT,
            };
            let pressed_at = (event.y - event.dy) as f32;
            // why: the far side of a turntable moves the opposite way to the near side.
            let far = pressed_at < (TITLEBAR_HEIGHT + height) * 0.5;
            canvas.orbit_drag = Some((event.x - event.dx, if far { 1.0 } else { -1.0 }));
        }
        let Some((last, direction)) = canvas.orbit_drag else {
            return;
        };
        if event.phase == DragPhase::Cancel {
            canvas.orbit_drag = None;
            return;
        }
        canvas.orbit_turn += (event.x - last) as f32 * TURN_PER_PX * direction;
        canvas.orbit_drag = (event.phase != DragPhase::End).then_some((event.x, direction));
    }

    pub(crate) fn apply_canvas(&mut self, action: CanvasAction) -> Option<BackendEffect> {
        match action {
            CanvasAction::SetPlainView(plain) => {
                self.edit_prefs(|prefs| prefs.plain_view = plain);
                None
            }
            CanvasAction::LoadRepoActivity => self.request(TaskCommand::RepoActivity {}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(phase: DragPhase, x: i32, y: i32, dx: i32) -> DragEvent {
        DragEvent {
            id: "orbit-ambient".into(),
            phase,
            x,
            y,
            dx,
            dy: 0,
        }
    }

    #[test]
    fn dragging_turns_the_orbit_the_way_the_side_under_the_pointer_moves() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.turn_orbit(&drag(DragPhase::Start, 130, 600, 30));
        state.turn_orbit(&drag(DragPhase::Move, 150, 600, 50));
        state.turn_orbit(&drag(DragPhase::End, 200, 600, 100));
        assert!((state.features.canvas.orbit_turn + 0.4).abs() < 1e-5);
        state.turn_orbit(&drag(DragPhase::Move, 900, 600, 800));
        assert!((state.features.canvas.orbit_turn + 0.4).abs() < 1e-5);

        state.turn_orbit(&drag(DragPhase::Start, 200, 100, 100));
        assert!(state.features.canvas.orbit_turn.abs() < 1e-5);
    }
}
