use crate::client::ApiError;
use crate::features::composer::LAUNCHER_DRAFT;
use crate::logic::integrations::linear_mentions::{issue_code, linear_context_item};
use crate::logic::integrations::linear_pane::{
    filter_linear_issues, find_linear_thread_links, group_linear_issues, parse_linear_filters,
    summarize_issue_dependencies, LinearPaneFilters, LinearPaneGroup,
};
use crate::logic::integrations::ticket_manager::{TicketManager, WaveRequest};
use crate::logic::threads::status_refs::StatusRefCache;
use crate::{AppState, BackendEffect};
use roger_core::{
    AnchorTo, ComposerAction, DockAction, LinearAction, LinearFacet, UiCommand, WaveSection,
};
use roger_protocol::{
    LinearAssignedIssue, LinearCommand, LinearError, LinearErrorCode, LinearIssue,
    LinearIssueScope, LinearWorkspace, StatusRefItem, TicketBatchSpawnItem,
    TicketBatchSpawnRequest, TicketBatchSpawnResponse, TicketReadiness, TicketWaveCandidate,
    TicketWaveResponse, WorkerCommand,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

const REFRESH_MS: i64 = 60_000;
const MAX_PRESELECTED: usize = 4;
const LAUNCHER_FIELD: &str = "launcher-input";
pub const LINEAR_ISSUE_POPOVER: &str = "linear-issue-popover";
pub const LINEAR_FILTER_MENU: &str = "linear-filter-menu";

pub fn linear_row_id(identifier: &str) -> String {
    format!("linear-issue-{}", identifier.to_ascii_lowercase())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LinearState {
    pub workspace: Option<LinearWorkspace>,
    pub truncated: bool,
    pub error: Option<LinearError>,
    pub loaded_at_ms: i64,
    pub ready_only: bool,
    pub selected: Option<String>,
    pub search_text: String,
    pub search_results: Vec<LinearIssue>,
    pub issues: HashMap<String, LinearIssue>,
    pub statuses: StatusRefCache,
    watched: Vec<String>,
    pub(crate) shown: std::collections::BTreeSet<String>,
    #[serde(skip)]
    pub(crate) ref_scan_key: Option<u64>,
    pub wave: WaveCard,
    pub last_batch: Option<TicketBatchSpawnResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveCard {
    pub manager: TicketManager,
    pub selected: BTreeSet<String>,
    pub extra: BTreeSet<String>,
    pub serialize_related: bool,
    pub blocked_open: bool,
    pub held_open: bool,
    signature: String,
    request_seq: u64,
    request_assignee: Option<LinearIssueScope>,
}

impl Default for WaveCard {
    fn default() -> Self {
        Self {
            manager: TicketManager::default(),
            selected: BTreeSet::new(),
            extra: BTreeSet::new(),
            serialize_related: true,
            blocked_open: false,
            held_open: false,
            signature: String::new(),
            request_seq: 0,
            request_assignee: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct WaveGroups<'a> {
    pub ready: Vec<&'a TicketWaveCandidate>,
    pub chained: Vec<&'a TicketWaveCandidate>,
    pub blocked: Vec<&'a TicketWaveCandidate>,
    pub held: Vec<&'a TicketWaveCandidate>,
}

pub fn wave_groups(wave: &TicketWaveResponse) -> WaveGroups<'_> {
    let mut groups = WaveGroups::default();
    for candidate in &wave.candidates {
        match candidate.readiness {
            TicketReadiness::Ready => groups.ready.push(candidate),
            TicketReadiness::Staged => groups.chained.push(candidate),
            TicketReadiness::BlockedInLinear => groups.blocked.push(candidate),
            TicketReadiness::Held => groups.held.push(candidate),
            TicketReadiness::Unknown => {}
        }
    }
    groups
        .ready
        .sort_by_key(|c| (c.priority, Reverse(c.unblock_count)));
    groups.chained.sort_by_key(|c| (c.wave, c.priority));
    groups
}

pub struct LinearListing<'a> {
    pub groups: Vec<LinearPaneGroup<'a>>,
    pub shown: usize,
}

fn facet_key(facet: LinearFacet) -> &'static str {
    match facet {
        LinearFacet::Projects => "projects",
        LinearFacet::Initiatives => "initiatives",
    }
}

fn close_popover(id: &str) -> BackendEffect {
    BackendEffect::Ui(UiCommand::ClosePopover { id: id.into() })
}

impl AppState {
    pub fn linear_scope(&self) -> LinearIssueScope {
        match self.prefs.linear_pane.assignee.as_deref() {
            Some("all") => LinearIssueScope::All,
            _ => LinearIssueScope::Me,
        }
    }

    pub fn linear_filters(&self) -> LinearPaneFilters {
        parse_linear_filters(&self.prefs.linear_pane.filters)
    }

    // why: without room beside the launcher the pane is an overlay, closed until asked for.
    pub fn linear_pane_shown(&self, beside: bool) -> bool {
        if beside {
            !self.prefs.linear_pane.pane_collapsed
        } else {
            self.linear_pane_open
        }
    }

    pub fn linear_loaded(&self) -> bool {
        self.features.linear.loaded_at_ms > 0 || !self.linear_issues.is_empty()
    }

    pub fn linear_loading(&self) -> bool {
        self.is_loading(LinearCommand::Assigned {
            assignee: self.linear_scope(),
        })
    }

    pub fn linear_card_keys_from(cards: &[crate::DeckCard]) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for card in cards {
            if matches!(
                card.kind,
                crate::DeckCardKind::Blocked | crate::DeckCardKind::Thread
            ) {
                continue;
            }
            if !card.task_id.is_empty() {
                map.entry(card.task_id.clone())
                    .or_insert_with(|| card.id.clone());
            }
            if let Some(ask) = &card.ask {
                map.entry(ask.parent_id.clone())
                    .or_insert_with(|| card.id.clone());
                for (task_id, _) in &ask.waiting {
                    map.entry(task_id.clone())
                        .or_insert_with(|| card.id.clone());
                }
            }
        }
        map
    }

    pub fn linear_listing(&self, card_keys: &HashMap<String, String>) -> LinearListing<'_> {
        let filters = self.linear_filters();
        let has_filters = !filters.projects.is_empty() || !filters.initiatives.is_empty();
        let mut groups = group_linear_issues(&self.linear_issues);
        let kept_ptrs: Option<std::collections::HashSet<usize>> = has_filters.then(|| {
            filter_linear_issues(&self.linear_issues, &filters)
                .into_iter()
                .map(|issue| std::ptr::from_ref(issue) as usize)
                .collect()
        });
        let ready_only = self.features.linear.ready_only;
        if kept_ptrs.is_some() || ready_only {
            let keep = |issue: &LinearAssignedIssue| {
                kept_ptrs
                    .as_ref()
                    .is_none_or(|set| set.contains(&(std::ptr::from_ref(issue) as usize)))
                    && (!ready_only
                        || summarize_issue_dependencies(issue).is_ready
                            && find_linear_thread_links(&self.tasks, &issue.identifier, card_keys)
                                .is_empty())
            };
            for group in &mut groups {
                group.issues.retain(|issue| keep(issue));
            }
            groups.retain(|group| !group.issues.is_empty());
        }
        let shown = groups.iter().map(|group| group.issues.len()).sum();
        LinearListing { groups, shown }
    }

    pub fn status_of(&self, reference: &str) -> Option<&StatusRefItem> {
        self.features.linear.statuses.item(reference)
    }

    pub fn wave_spawn_items(&self) -> Vec<TicketBatchSpawnItem> {
        let card = &self.features.linear.wave;
        let Some(wave) = &card.manager.wave else {
            return Vec::new();
        };
        let groups = wave_groups(wave);
        let ticked = groups.ready.iter().chain(&groups.chained);
        let ticked = ticked.filter(|c| card.selected.contains(&c.identifier));
        let held = groups.held.iter();
        let held = held.filter(|c| card.extra.contains(&c.identifier));
        ticked
            .map(|candidate| (candidate, false))
            .chain(held.map(|candidate| (candidate, true)))
            .map(|(candidate, allow_multiple)| TicketBatchSpawnItem {
                identifier: candidate.identifier.clone(),
                project_id: candidate.target_project_id.clone(),
                allow_multiple,
                ..TicketBatchSpawnItem::default()
            })
            .collect()
    }

    pub fn free_slots(&self) -> Option<usize> {
        let compute = self.compute.as_ref()?;
        Some((compute.max_concurrent_tasks as usize).saturating_sub(compute.active_tasks))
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
                self.forget_linear_issues();
                self.features.linear.error = None;
                return self.load_linear_issues();
            }
            LinearAction::ToggleFilter { facet, reference } => {
                let filters = self.linear_filters();
                let mut selected = match facet {
                    LinearFacet::Projects => filters.projects,
                    LinearFacet::Initiatives => filters.initiatives,
                };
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
                self.features.linear.ready_only = false;
                self.edit_prefs(|prefs| prefs.linear_pane.filters = serde_json::json!({}));
            }
            LinearAction::ToggleReady => {
                self.features.linear.ready_only = !self.features.linear.ready_only;
            }
            LinearAction::SetGroupExpanded { key, expanded } => self.edit_prefs(|prefs| {
                prefs.linear_pane.group_overrides.insert(key, expanded);
            }),
            LinearAction::SetPaneCollapsed(collapsed) => {
                self.linear_pane_open = false;
                self.edit_prefs(|prefs| prefs.linear_pane.pane_collapsed = collapsed);
                let age = self.now_ms - self.features.linear.loaded_at_ms;
                if !collapsed && (!self.linear_loaded() || age >= REFRESH_MS) {
                    return self.load_linear_issues();
                }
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
            LinearAction::OpenIssue(id) => {
                let issue = self.linear_issue(&id)?;
                let identifier = issue_code(&issue).to_string();
                let anchor = AnchorTo::Node(linear_row_id(&identifier));
                self.features.linear.selected = Some(issue.id);
                self.enqueue(LinearCommand::Issue { id: identifier });
                return Some(BackendEffect::Ui(UiCommand::TogglePopover {
                    id: LINEAR_ISSUE_POPOVER.into(),
                    anchor,
                }));
            }
            LinearAction::Start(id) => return self.start_linear_issue(&id),
            LinearAction::OpenThread(task_id) => {
                self.linear_pane_open = false;
                return self.apply_dock(DockAction::Open(task_id));
            }
            LinearAction::OpenWave => {
                self.linear_pane_open = false;
                let scope = self.linear_scope();
                let card = &mut self.features.linear.wave;
                let request = card.manager.open_card(Some(scope));
                card.signature.clear();
                card.serialize_related = true;
                card.blocked_open = false;
                card.held_open = false;
                if self.compute.is_none() {
                    self.enqueue(WorkerCommand::Compute {});
                }
                return self.send_wave_request(request);
            }
            LinearAction::RefreshWave => {
                let request = self.features.linear.wave.manager.begin_refresh(None, true);
                return self.send_wave_request(request);
            }
            LinearAction::CloseWave => self.features.linear.wave.manager.close_card(),
            LinearAction::ToggleTicket(identifier) => {
                let card = &mut self.features.linear.wave;
                if !card.manager.is_spawning && !card.selected.remove(&identifier) {
                    card.selected.insert(identifier);
                }
            }
            LinearAction::ToggleExtraThread(identifier) => {
                let card = &mut self.features.linear.wave;
                if !card.manager.is_spawning && !card.extra.remove(&identifier) {
                    card.extra.insert(identifier);
                }
            }
            LinearAction::ToggleSerializeRelated => {
                let card = &mut self.features.linear.wave;
                if !card.manager.is_spawning {
                    card.serialize_related = !card.serialize_related;
                }
            }
            LinearAction::ToggleWaveSection(section) => {
                let card = &mut self.features.linear.wave;
                match section {
                    WaveSection::Blocked => card.blocked_open = !card.blocked_open,
                    WaveSection::Held => card.held_open = !card.held_open,
                }
            }
            LinearAction::QueueWave {
                items,
                serialize_related,
            } => {
                if items.is_empty() || self.features.linear.wave.manager.is_spawning {
                    return None;
                }
                let effect = self.request(LinearCommand::SpawnTickets {
                    body: TicketBatchSpawnRequest {
                        items,
                        serialize_related: Some(serialize_related),
                    },
                });
                if effect.is_some() {
                    self.features.linear.wave.manager.begin_spawn();
                }
                return effect;
            }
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

    fn start_linear_issue(&mut self, id: &str) -> Option<BackendEffect> {
        let issue = self.linear_issue(id)?;
        let item = linear_context_item(&issue);
        let code = issue_code(&issue).to_string();
        self.linear_pane_open = false;
        self.pending_effects
            .push(close_popover(LINEAR_ISSUE_POPOVER));
        let attached = self.features.composer.extras.get(LAUNCHER_DRAFT);
        let attached = attached.is_some_and(|extras| {
            let mut context = extras.context.iter();
            context.any(|known| known.id.eq_ignore_ascii_case(&item.id))
        });
        if attached {
            self.set_info_toast(format!("{code} is already attached"));
        } else {
            self.apply_composer(ComposerAction::AttachContext {
                draft: LAUNCHER_DRAFT.to_string(),
                item,
            });
            if !self.features.linear.issues.contains_key(&issue.id) {
                self.enqueue(LinearCommand::Issue { id: code });
            }
        }
        // why: the popover has to close first, or closing it takes the focus back to the row.
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::Focus {
                id: LAUNCHER_FIELD.into(),
            }));
        None
    }

    fn send_wave_request(&mut self, request: WaveRequest) -> Option<BackendEffect> {
        let card = &mut self.features.linear.wave;
        card.request_seq = request.seq;
        card.request_assignee = request.assignee;
        if !self.connection.is_live() {
            let reason = "Suggested waves need a running backend.".to_string();
            card.manager.finish_refresh(request.seq, Err(reason));
            return None;
        }
        // why: `None` here means the same read is already on its way and will answer this one.
        self.request(LinearCommand::TicketWaves {
            assignee: request.assignee,
            force: request.is_forced,
        })
    }

    pub(crate) fn receive_ticket_wave(
        &mut self,
        assignee: Option<LinearIssueScope>,
        result: Result<TicketWaveResponse, String>,
    ) {
        let free = self.free_slots();
        let card = &mut self.features.linear.wave;
        if assignee != card.request_assignee {
            return;
        }
        card.manager.finish_refresh(card.request_seq, result);
        let Some(wave) = &card.manager.wave else {
            return;
        };
        let mut signature = wave.fetched_at.clone().unwrap_or_default();
        for candidate in &wave.candidates {
            signature.push_str(&format!(
                ",{}:{:?}",
                candidate.identifier, candidate.readiness
            ));
        }
        if signature == card.signature {
            return;
        }
        let ready = wave_groups(wave).ready;
        let limit = match free {
            Some(0) => MAX_PRESELECTED,
            Some(free) => MAX_PRESELECTED.min(free),
            None => MAX_PRESELECTED,
        };
        card.selected = ready
            .iter()
            .take(limit)
            .map(|c| c.identifier.clone())
            .collect();
        card.extra.clear();
        card.signature = signature;
    }

    pub(crate) fn receive_ticket_batch(&mut self, batch: TicketBatchSpawnResponse) {
        let started = batch.spawned.len();
        let skipped = batch.skipped.len();
        let tickets =
            |count: usize| format!("{count} {}", if count == 1 { "ticket" } else { "tickets" });
        match (started, batch.skipped.first()) {
            (0, None) => {}
            (0, Some(first)) => {
                let reason = first.reason.clone();
                self.set_warning_toast(format!("Skipped {}: {reason}", tickets(skipped)));
            }
            (_, None) => self.set_success_toast(format!("Queued {}", tickets(started))),
            (_, Some(_)) => {
                self.set_warning_toast(format!("Queued {} ({skipped} skipped)", tickets(started)))
            }
        }
        self.features.linear.last_batch = Some(batch);
        let again = self.features.linear.wave.manager.finish_spawn(Ok(()));
        if started > 0 {
            self.features.linear.wave.manager.close_card();
        } else if let Some(request) =
            again.filter(|_| self.features.linear.wave.manager.is_card_open)
        {
            let effect = self.send_wave_request(request);
            self.pending_effects.extend(effect);
        }
        self.pending_effects.push(BackendEffect::RefreshBootstrap);
        self.enqueue(WorkerCommand::Compute {});
    }

    pub(crate) fn ticket_batch_failed(&mut self, error: &ApiError) {
        let manager = &mut self.features.linear.wave.manager;
        manager.finish_spawn(Err(error.message.clone()));
    }

    pub(crate) fn load_linear_issues(&mut self) -> Option<BackendEffect> {
        self.request(LinearCommand::Assigned {
            assignee: self.linear_scope(),
        })
    }

    pub(crate) fn receive_linear_issues(&mut self, issues: Vec<LinearAssignedIssue>, cut: bool) {
        self.features.linear.error = None;
        self.features.linear.truncated = cut;
        self.features.linear.loaded_at_ms = self.now_ms.max(1);
        self.linear_issues = issues;
    }

    fn forget_linear_issues(&mut self) {
        self.linear_issues.clear();
        self.features.linear.truncated = false;
        self.features.linear.loaded_at_ms = 0;
        self.features.linear.selected = None;
    }

    pub(crate) fn linear_failed(&mut self, error: &ApiError) {
        let code = error
            .code()
            .and_then(|code| serde_json::from_value(code.into()).ok())
            .unwrap_or(LinearErrorCode::Upstream);
        // why: with no key or a rejected one, the old list may belong to someone else.
        if matches!(code, LinearErrorCode::NotConfigured | LinearErrorCode::Auth) {
            self.forget_linear_issues();
        }
        self.features.linear.error = Some(LinearError {
            message: error.message.clone(),
            code,
        });
    }

    pub(crate) fn poll_linear(&mut self) {
        self.poll_mention_search();
        self.watch_shown_references();
        let now = self.now_ms;
        let statuses = &mut self.features.linear.statuses;
        statuses.poll(now);
        for refs in statuses.take_batches(now) {
            self.enqueue(LinearCommand::StatusRefs { refs });
        }
        let shown = self.linear_pane_open || !self.prefs.linear_pane.pane_collapsed;
        if shown && self.poll_due("linear", REFRESH_MS) {
            let effect = self.load_linear_issues();
            self.pending_effects.extend(effect);
        }
    }
}
