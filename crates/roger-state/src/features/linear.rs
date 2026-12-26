use crate::client::ApiError;
use crate::logic::threads::status_refs::StatusRefCache;
use crate::{AppState, BackendEffect};
use roger_core::{LinearAction, LinearFacet};
use roger_protocol::{
    LinearCommand, LinearError, LinearErrorCode, LinearIssue, LinearIssueRef, LinearIssueScope,
    LinearWorkspace, StatusRefItem, TicketBatchSpawnResponse, TicketWaveResponse,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const REFRESH_MS: i64 = 60_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LinearState {
    pub workspace: Option<LinearWorkspace>,
    pub truncated: bool,
    pub error: Option<LinearError>,
    pub search_text: String,
    pub search_results: Vec<LinearIssue>,
    pub issues: HashMap<String, LinearIssue>,
    pub statuses: StatusRefCache,
    watched: Vec<String>,
    pub wave_open: bool,
    pub wave: Option<TicketWaveResponse>,
    /// What came of the last batch of tickets started together.
    pub last_batch: Option<TicketBatchSpawnResponse>,
}

fn facet_key(facet: LinearFacet) -> &'static str {
    match facet {
        LinearFacet::Projects => "projects",
        LinearFacet::Initiatives => "initiatives",
    }
}

impl AppState {
    pub fn linear_scope(&self) -> LinearIssueScope {
        match self.prefs.linear_pane.assignee.as_deref() {
            Some("all") => LinearIssueScope::All,
            _ => LinearIssueScope::Me,
        }
    }

    pub fn linear_filters(&self, facet: LinearFacet) -> Vec<LinearIssueRef> {
        let saved = &self.prefs.linear_pane.filters[facet_key(facet)];
        let refs = saved.as_array().into_iter().flatten();
        refs.filter_map(|item| LinearIssueRef::deserialize(item).ok())
            .collect()
    }

    pub fn status_of(&self, reference: &str) -> Option<&StatusRefItem> {
        self.features.linear.statuses.item(reference)
    }

    pub(crate) fn apply_linear(&mut self, action: LinearAction) -> Option<BackendEffect> {
        match action {
            LinearAction::Refresh => return self.load_linear_issues(),
            LinearAction::SetScope(scope) => {
                if scope == self.linear_scope() {
                    return None;
                }
                let name = match scope {
                    LinearIssueScope::Me => "me",
                    LinearIssueScope::All => "all",
                };
                self.edit_prefs(|prefs| prefs.linear_pane.assignee = Some(name.to_string()));
                // why: the other scope's issues must not show under this one while it loads.
                self.linear_issues.clear();
                self.features.linear.error = None;
                return self.load_linear_issues();
            }
            LinearAction::ToggleFilter { facet, reference } => {
                let mut selected = self.linear_filters(facet);
                match selected.iter().position(|item| item.id == reference.id) {
                    Some(index) => {
                        selected.remove(index);
                    }
                    None => selected.push(reference),
                }
                self.edit_prefs(|prefs| {
                    let filters = &mut prefs.linear_pane.filters;
                    if !filters.is_object() {
                        *filters = serde_json::json!({});
                    }
                    filters[facet_key(facet)] = serde_json::json!(selected);
                });
            }
            LinearAction::ClearFilters => {
                self.edit_prefs(|prefs| prefs.linear_pane.filters = serde_json::json!({}));
            }
            LinearAction::SetGroupExpanded { key, expanded } => self.edit_prefs(|prefs| {
                prefs.linear_pane.group_overrides.insert(key, expanded);
            }),
            LinearAction::SetPaneCollapsed(collapsed) => {
                self.edit_prefs(|prefs| prefs.linear_pane.pane_collapsed = collapsed);
            }
            LinearAction::Search(text) => {
                self.features.linear.search_text = text.clone();
                if text.trim().is_empty() {
                    self.features.linear.search_results.clear();
                    return None;
                }
                return self.request(LinearCommand::Search {
                    q: Some(text.trim().to_string()),
                    status: None,
                });
            }
            LinearAction::OpenWave { force } => {
                self.features.linear.wave_open = true;
                return self.request(LinearCommand::TicketWaves {
                    assignee: Some(self.linear_scope()),
                    force,
                });
            }
            LinearAction::CloseWave => self.features.linear.wave_open = false,
            LinearAction::WatchStatuses(refs) => {
                let now = self.now_ms;
                let linear = &mut self.features.linear;
                for gone in linear.watched.iter().filter(|known| !refs.contains(known)) {
                    linear.statuses.unwatch(gone);
                }
                for reference in refs.iter().filter(|r| !linear.watched.contains(r)) {
                    linear.statuses.watch(reference, now);
                }
                linear.watched = refs;
            }
        }
        None
    }

    pub(crate) fn load_linear_issues(&mut self) -> Option<BackendEffect> {
        self.request(LinearCommand::Assigned {
            assignee: self.linear_scope(),
        })
    }

    pub(crate) fn linear_failed(&mut self, error: &ApiError) {
        let code = error
            .code()
            .and_then(|code| serde_json::from_value(code.into()).ok())
            .unwrap_or(LinearErrorCode::Unknown);
        self.features.linear.error = Some(LinearError {
            message: error.message.clone(),
            code,
        });
    }

    pub(crate) fn poll_linear(&mut self) {
        self.poll_mention_search();
        let now = self.now_ms;
        let statuses = &mut self.features.linear.statuses;
        statuses.poll(now);
        for refs in statuses.take_batches(now) {
            self.enqueue(LinearCommand::StatusRefs { refs });
        }
        if self.linear_pane_open && self.poll_due("linear", REFRESH_MS) {
            let effect = self.load_linear_issues();
            self.pending_effects.extend(effect);
        }
        if self.features.linear.wave_open && self.poll_due("wave", REFRESH_MS) {
            self.enqueue(LinearCommand::TicketWaves {
                assignee: Some(self.linear_scope()),
                force: false,
            });
        }
    }
}
