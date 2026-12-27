mod legacy_import;
mod store;

pub use legacy_import::{import_legacy_prefs, ImportOutcome};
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
    /// why: set once the Electron app's preferences are copied, so they are never read again.
    pub legacy_import: Option<LegacyImport>,
    pub approvals: Vec<ApprovalRule>,
    /// why: rules removed here before the copy was made, which the copy must leave out.
    pub revoked_before_import: Vec<RevokedRule>,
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
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubPrefs {
    pub address: Option<String>,
    pub connected: bool,
    pub hub_name: Option<String>,
    pub last_seen_ms: Option<i64>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            version: PREFS_VERSION,
            legacy_import: None,
            approvals: Vec::new(),
            revoked_before_import: Vec::new(),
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
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LegacyImport {
    pub origin: Option<String>,
    pub rules: usize,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedRule {
    pub project_id: String,
    /// why: `None` covers every rule in the project.
    pub tool_key: Option<String>,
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
    pub fn revoke_rule(&mut self, id: &str) -> bool {
        let Some(index) = self.approvals.iter().position(|rule| rule.id == id) else {
            return false;
        };
        let rule = self.approvals.remove(index);
        self.remember_revoked(rule.project_id, Some(rule.tool_key));
        true
    }

    pub fn revoke_project(&mut self, project_id: &str) -> usize {
        let before = self.approvals.len();
        self.approvals.retain(|rule| rule.project_id != project_id);
        self.remember_revoked(project_id.to_string(), None);
        before - self.approvals.len()
    }

    fn remember_revoked(&mut self, project_id: String, tool_key: Option<String>) {
        if self.legacy_import.is_none() {
            self.revoked_before_import.push(RevokedRule {
                project_id,
                tool_key,
            });
        }
    }
}
