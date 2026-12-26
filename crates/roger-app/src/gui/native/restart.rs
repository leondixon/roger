use super::*;
use roger_state::features::shell::RestartState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Carried {
    windows: Vec<RestartState>,
    quick: Option<QuickDraft>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct QuickDraft {
    pub text: String,
    pub project: Option<String>,
}

#[derive(Default)]
pub(super) struct Restart {
    windows: Vec<RestartState>,
    screens: Vec<(SessionId, RestartState)>,
    pub quick: Option<QuickDraft>,
    pub carried_out: Option<String>,
}

impl Restart {
    pub fn from_backend(backend: Option<&BackendHandle>) -> Self {
        let Some(json) = backend.and_then(BackendHandle::carried) else {
            return Self::default();
        };
        match serde_json::from_str::<Carried>(json) {
            Ok(carried) => Self {
                windows: carried.windows,
                quick: carried.quick,
                ..Self::default()
            },
            // why: the new build may hold its state differently; it still has to start.
            Err(error) => {
                tracing::warn!("what was open before the restart is not readable: {error}");
                Self::default()
            }
        }
    }
}

impl NativeApp {
    pub(super) fn restore_unsent(&mut self, event_loop: &ActiveEventLoop, first: SessionId) {
        let windows = std::mem::take(&mut self.restart.windows);
        for (index, window) in windows.into_iter().enumerate() {
            let id = if index == 0 {
                first
            } else {
                self.open_main_window(event_loop)
            };
            if let Some(session) = self.sessions.get_mut(&id) {
                session.state.restore_unsent(&window);
                session.mark_dirty();
                self.restart.screens.push((id, window));
            }
        }
    }

    pub(super) fn restore_screens(&mut self) {
        let sessions = &mut self.sessions;
        self.restart.screens.retain(|(id, window)| {
            let Some(session) = sessions.get_mut(id) else {
                return false;
            };
            if !session.is_ready_for_messages() {
                return true;
            }
            session.restore_screen(window);
            false
        });
    }

    pub(super) fn carry_over(&mut self) {
        let main = self.main;
        let mut ids: Vec<SessionId> = self.main_windows().collect();
        ids.sort_by_key(|id| Some(*id) != main);
        let mut carried = Carried::default();
        for id in ids {
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            // why: a restart during startup must not lose what the last one had not restored yet.
            let waiting = self.restart.screens.iter().find(|(open, _)| *open == id);
            carried.windows.push(match waiting {
                Some((_, window)) => window.clone(),
                None => session.state.restart_state(),
            });
        }
        carried.quick = self
            .quick
            .and_then(|id| self.sessions.get(&id))
            .filter(|session| !session.state.composer_text.trim().is_empty())
            .map(|session| QuickDraft {
                text: session.state.composer_text.clone(),
                project: session.state.selected_project.clone(),
            })
            .or_else(|| self.restart.quick.take());
        match serde_json::to_string(&carried) {
            Ok(json) => self.restart.carried_out = Some(json),
            Err(error) => tracing::warn!("unsent text cannot be kept: {error}"),
        }
    }
}
