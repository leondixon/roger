use crate::{AppState, BackendEffect};
use roger_core::GuideAction;
use roger_protocol::{ChangeGuideResponse, ReviewCommand};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GuideState {
    pub guides: HashMap<String, ChangeGuideResponse>,
    /// Hunks ticked off, by thread.
    viewed: HashMap<String, BTreeSet<String>>,
}

impl GuideState {
    pub fn is_viewed(&self, task_id: &str, key: &str) -> bool {
        self.viewed
            .get(task_id)
            .is_some_and(|keys| keys.contains(key))
    }
}

impl AppState {
    pub(crate) fn apply_guide(&mut self, action: GuideAction) -> Option<BackendEffect> {
        match action {
            GuideAction::Load(task_id) => self.request(ReviewCommand::Guide { task_id }),
            GuideAction::Generate(task_id) => {
                self.request(ReviewCommand::GenerateGuide { task_id })
            }
            GuideAction::SetViewed {
                task_id,
                key,
                viewed,
            } => {
                let keys = self.features.guide.viewed.entry(task_id).or_default();
                if viewed {
                    keys.insert(key);
                } else {
                    keys.remove(&key);
                }
                None
            }
        }
    }
}
