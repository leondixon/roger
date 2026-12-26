use crate::events::TaskHome;
use crate::{AppState, BackendEffect};
use roger_core::{CanvasAction, CanvasMode, DragEvent, DragPhase, ViewMode};
use roger_protocol::OrchTask;
use roger_protocol::{RepoActivityResponse, TaskCommand};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasState {
    pub repo_activity: Option<RepoActivityResponse>,
    #[serde(skip)]
    pub orbit_events: OrbitEvents,
    #[serde(skip)]
    pub orbit_turn: f32,
    #[serde(skip)]
    orbit_drag: Option<(i32, f32)>,
    #[serde(skip)]
    pub(crate) window_height: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrbitEvent {
    pub task_id: String,
    pub seq: u32,
    pub slot: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrbitEvents {
    pub arrived: Vec<OrbitEvent>,
    pub merged: Vec<OrbitEvent>,
    pub nod: Option<u32>,
    last_seq: u32,
}

impl OrbitEvents {
    fn event(&mut self, task_id: &str, slot: usize) -> OrbitEvent {
        self.last_seq += 1;
        OrbitEvent {
            task_id: task_id.to_string(),
            seq: self.last_seq,
            slot,
        }
    }
}

pub const ORBIT_DRAG: &str = "orbit-";
const TURN_PER_PX: f32 = 0.004;
const TITLEBAR_HEIGHT: f32 = 50.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 820.0;

impl AppState {
    fn orbit_shown(&self) -> bool {
        self.view_mode == ViewMode::Main
            && self.canvas_mode == CanvasMode::Orbit25
            && !self.prefs.plain_view
    }

    pub(crate) fn note_orbit_change(&mut self, task: &OrchTask, home: TaskHome) {
        if !self.orbit_shown() {
            return;
        }
        let slot = self.tasks.iter().position(|known| known.id == task.id);
        let events = &mut self.features.canvas.orbit_events;
        match slot {
            None if home == TaskHome::Active => {
                events.merged.retain(|event| event.task_id != task.id);
                let event = events.event(&task.id, self.tasks.len());
                events.arrived.push(event);
            }
            Some(slot) if home == TaskHome::Finished => {
                let event = events.event(&task.id, slot);
                events.merged.push(event);
            }
            _ => {}
        }
    }

    pub(crate) fn nod_roger(&mut self) {
        let events = &mut self.features.canvas.orbit_events;
        events.last_seq += 1;
        events.nod = Some(events.last_seq);
    }

    /// why: an orbit that comes back into view must not replay what happened out of sight.
    pub(crate) fn forget_unseen_orbit_events(&mut self) {
        if !self.orbit_shown() {
            let events = &mut self.features.canvas.orbit_events;
            events.arrived.clear();
            events.merged.clear();
            events.nod = None;
        }
    }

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
    use roger_protocol::OrchTaskStatus;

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

    #[test]
    fn only_new_and_merged_threads_seen_on_the_orbit_are_remembered() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        let mut task = OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        };
        state.receive_task(task.clone());
        state.receive_task(task.clone());
        assert_eq!(state.features.canvas.orbit_events.arrived.len(), 1);

        task.status = OrchTaskStatus::Completed;
        state.receive_task(task.clone());
        assert!(state.features.canvas.orbit_events.merged.is_empty());
        task.merged_at = Some("2026-12-26T00:00:00Z".into());
        state.receive_task(task.clone());
        assert_eq!(state.features.canvas.orbit_events.merged.len(), 1);

        state.apply_action(CanvasAction::SetPlainView(true).into());
        assert!(state.features.canvas.orbit_events.merged.is_empty());
        task.id = "otask_2".into();
        task.status = OrchTaskStatus::Running;
        state.receive_task(task);
        assert!(state.features.canvas.orbit_events.arrived.is_empty());
    }
}
