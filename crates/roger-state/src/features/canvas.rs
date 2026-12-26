use crate::{AppState, BackendEffect};
use roger_core::CanvasAction;
use roger_protocol::{RepoActivityResponse, TaskCommand};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasState {
    pub repo_activity: Option<RepoActivityResponse>,
}

impl AppState {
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
