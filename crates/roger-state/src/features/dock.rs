use super::toggle;
use crate::{AppState, BackendEffect};
use roger_core::DockAction;
use roger_protocol::OrchTask;

const MAX_ACKNOWLEDGED: usize = 200;

impl AppState {
    pub(crate) fn apply_dock(&mut self, action: DockAction) -> Option<BackendEffect> {
        match action {
            DockAction::ToggleSection(section) => {
                self.edit_prefs(|prefs| toggle(&mut prefs.collapsed_thread_sections, section));
            }
            DockAction::DismissEnded(task_id) => {
                let now = self.now_ms;
                self.edit_prefs(|prefs| {
                    prefs.dismissed_ended_tasks.insert(task_id, now);
                });
            }
        }
        None
    }

    pub fn is_section_collapsed(&self, section: &str) -> bool {
        self.prefs
            .collapsed_thread_sections
            .iter()
            .any(|known| known == section)
    }

    /// Failed and cancelled threads the user has not hidden.
    pub fn visible_ended_tasks(&self) -> impl Iterator<Item = &OrchTask> {
        self.failed_tasks
            .iter()
            .filter(|task| !self.prefs.dismissed_ended_tasks.contains_key(&task.id))
    }

    pub(crate) fn acknowledge_task(&mut self, task_id: &str) {
        self.edit_prefs(|prefs| {
            let known = &mut prefs.acknowledged_task_ids;
            known.retain(|id| id != task_id);
            known.push(task_id.to_string());
            let excess = known.len().saturating_sub(MAX_ACKNOWLEDGED);
            known.drain(..excess);
        });
    }

    pub(crate) fn unacknowledge_task(&mut self, task_id: &str) {
        self.edit_prefs(|prefs| prefs.acknowledged_task_ids.retain(|id| id != task_id));
    }
}
