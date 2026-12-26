use crate::{AppState, BackendEffect};
use roger_core::DiffAction;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffState {
    reviewed: HashMap<String, BTreeSet<String>>,
}

impl DiffState {
    pub fn is_reviewed(&self, task_id: &str, path: &str) -> bool {
        self.reviewed
            .get(task_id)
            .is_some_and(|paths| paths.contains(path))
    }

    pub fn reviewed_count(&self, task_id: &str) -> usize {
        self.reviewed.get(task_id).map_or(0, BTreeSet::len)
    }
}

impl AppState {
    pub(crate) fn apply_diff(&mut self, action: DiffAction) -> Option<BackendEffect> {
        let DiffAction::SetReviewed {
            task_id,
            path,
            reviewed,
        } = action;
        let paths = self.features.diff.reviewed.entry(task_id).or_default();
        if reviewed {
            paths.insert(path);
        } else {
            paths.remove(&path);
        }
        None
    }
}
