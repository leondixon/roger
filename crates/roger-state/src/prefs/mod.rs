mod store;

pub use store::{open_prefs, read_prefs, save_prefs, Notice, OpenedPrefs, PREFS_FILE};

use crate::approvals::ApprovalRule;
use crate::logic::integrations::shortcuts::ShortcutBinding;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const PREFS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub version: u32,
    pub approvals: Vec<ApprovalRule>,
    pub shortcuts: Vec<ShortcutBinding>,
    pub plain_view: bool,
    pub canvas_view: Option<String>,
    pub orbit_style: Option<String>,
    pub collapsed_thread_sections: Vec<String>,
    pub acknowledged_task_ids: Vec<String>,
    pub dismissed_ended_tasks: BTreeMap<String, i64>,
    pub reply_cards: Option<Value>,
    pub slack_pane_collapsed: bool,
    pub linear_pane: LinearPanePrefs,
    pub last_announced_resume: Option<String>,
    pub last_active_at_ms: Option<i64>,
    pub thread_last_seen_ms: BTreeMap<String, i64>,
    pub setup_seen: bool,
    pub hub: HubPrefs,
    #[serde(default)]
    pub dev_auto_sync: Option<bool>,
    pub new_thread_draft: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubPrefs {
    pub address: Option<String>,
    pub connected: bool,
    pub hub_name: Option<String>,
    pub last_seen_ms: Option<i64>,
    pub dismissed_transfer: Option<String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            version: PREFS_VERSION,
            approvals: Vec::new(),
            shortcuts: Vec::new(),
            plain_view: false,
            canvas_view: None,
            orbit_style: None,
            collapsed_thread_sections: Vec::new(),
            acknowledged_task_ids: Vec::new(),
            dismissed_ended_tasks: BTreeMap::new(),
            reply_cards: None,
            slack_pane_collapsed: false,
            linear_pane: LinearPanePrefs::default(),
            last_announced_resume: None,
            last_active_at_ms: None,
            thread_last_seen_ms: BTreeMap::new(),
            setup_seen: false,
            hub: HubPrefs::default(),
            dev_auto_sync: None,
            new_thread_draft: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LinearPanePrefs {
    pub pane_collapsed: bool,
    pub group_overrides: BTreeMap<String, bool>,
    pub filters: Value,
    pub assignee: Option<String>,
}

impl UiPrefs {
    pub fn dev_auto_sync_enabled(&self) -> bool {
        self.dev_auto_sync.unwrap_or(true)
    }

    pub fn revoke_rule(&mut self, id: &str) -> bool {
        let Some(index) = self.approvals.iter().position(|rule| rule.id == id) else {
            return false;
        };
        self.approvals.remove(index);
        true
    }

    pub fn revoke_project(&mut self, project_id: &str) -> usize {
        let before = self.approvals.len();
        self.approvals.retain(|rule| rule.project_id != project_id);
        before - self.approvals.len()
    }
}
