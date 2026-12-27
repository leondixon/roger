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

    pub fn linear_card_keys(&self) -> HashMap<String, String> {
        Self::linear_card_keys_from(&self.deck_cards())
    }

    pub fn linear_card_keys_from(cards: &[crate::DeckCard]) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for card in cards {
            if card.kind == crate::DeckCardKind::Blocked {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::UiAction;
    use roger_protocol::{
        ApiCommand, ApiResponse, ComputeSnapshot, LinearAssignedIssues, LinearIssueRef,
        LinearIssueResponse, LinearIssueState, LinearIssuesResponse, LinearReply, OrchTask,
        SettingsCommand, TicketBatchSkippedItem, TicketBatchSpawnedTask,
    };
    use serde_json::json;

    fn issue(number: u8, state: &str) -> LinearAssignedIssue {
        LinearAssignedIssue {
            id: format!("lin-{number}"),
            identifier: format!("ACME-{number}"),
            title: format!("Ticket {number}"),
            url: format!("https://linear.app/acme/issue/ACME-{number}"),
            state: LinearIssueState {
                name: state.into(),
                state_type: "unstarted".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.now_ms = 1_000_000;
        state.prefs_writable = true;
        state.receive_linear_issues(vec![issue(1, "Todo"), issue(2, "Todo")], false);
        state.take_effects();
        state
    }

    fn act(state: &mut AppState, action: LinearAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    fn command(effect: &BackendEffect) -> Option<&LinearCommand> {
        match effect {
            BackendEffect::Api(command) => match &**command {
                ApiCommand::Linear(command) => Some(command),
                _ => None,
            },
            _ => None,
        }
    }

    fn sent(effects: &[BackendEffect]) -> Vec<LinearCommand> {
        effects.iter().filter_map(command).cloned().collect()
    }

    fn answer(state: &mut AppState, to: LinearCommand, reply: LinearReply) {
        state.apply_response(&ApiCommand::Linear(to), ApiResponse::Linear(reply));
    }

    fn fail(state: &mut AppState, to: LinearCommand, code: Option<&str>) {
        let mut error = ApiError::local("Linear said no");
        if let Some(code) = code {
            error.data = json!({ "code": code });
        }
        state.apply_failure(&ApiCommand::Linear(to), &error);
    }

    fn shown(state: &AppState) -> Vec<&str> {
        let listing = state.linear_listing(&HashMap::new());
        let issues = listing.groups.iter().flat_map(|group| &group.issues);
        issues.map(|issue| issue.identifier.as_str()).collect()
    }

    fn assigned(scope: LinearIssueScope) -> LinearCommand {
        LinearCommand::Assigned { assignee: scope }
    }

    #[test]
    fn refresh_asks_once_and_a_failure_keeps_the_list() {
        let mut state = live();
        let effect = act(&mut state, LinearAction::Refresh).unwrap();
        assert_eq!(command(&effect), Some(&assigned(LinearIssueScope::Me)));
        assert!(state.linear_loading());
        assert_eq!(act(&mut state, LinearAction::Refresh), None);
        fail(
            &mut state,
            assigned(LinearIssueScope::Me),
            Some("rate_limited"),
        );
        let error = state.features.linear.error.as_ref().unwrap();
        assert_eq!(error.code, LinearErrorCode::RateLimited);
        assert_eq!(state.linear_issues.len(), 2);
        assert!(!state.linear_loading());
    }

    #[test]
    fn a_rejected_key_drops_the_list_and_an_answer_clears_the_error() {
        let mut state = live();
        fail(&mut state, assigned(LinearIssueScope::Me), Some("auth"));
        assert!(state.linear_issues.is_empty());
        assert!(!state.linear_loaded());
        answer(
            &mut state,
            assigned(LinearIssueScope::Me),
            LinearReply::Assigned(Box::new(LinearAssignedIssues {
                issues: vec![issue(3, "Todo")],
                truncated: true,
            })),
        );
        assert_eq!(state.features.linear.error, None);
        assert!(state.features.linear.truncated);
        assert_eq!(shown(&state), ["ACME-3"]);
    }

    #[test]
    fn changing_the_assignee_is_remembered_and_drops_the_other_list() {
        let mut state = live();
        let effect = act(&mut state, LinearAction::SetScope(LinearIssueScope::All));
        assert!(state.linear_issues.is_empty());
        assert_eq!(state.prefs.linear_pane.assignee.as_deref(), Some("all"));
        let mut effects = state.take_effects();
        effects.extend(effect);
        assert_eq!(sent(&effects), [assigned(LinearIssueScope::All)]);
        assert!(effects.contains(&BackendEffect::SavePrefs));

        // why: the answer for "mine" arrives after the user has moved to "all".
        let late = LinearAssignedIssues {
            issues: vec![issue(9, "Todo")],
            truncated: false,
        };
        answer(
            &mut state,
            assigned(LinearIssueScope::Me),
            LinearReply::Assigned(Box::new(late)),
        );
        assert!(state.linear_issues.is_empty());
        assert_eq!(
            act(&mut state, LinearAction::SetScope(LinearIssueScope::All)),
            None
        );
    }

    #[test]
    fn filters_narrow_the_list_and_are_remembered() {
        let mut state = live();
        state.linear_issues[0].project = Some(roger_protocol::LinearIssueProject {
            id: "site".into(),
            name: "Website".into(),
            initiatives: Vec::new(),
        });
        let toggle = LinearAction::ToggleFilter {
            facet: LinearFacet::Projects,
            reference: LinearIssueRef {
                id: "site".into(),
                name: "Website".into(),
            },
        };
        act(&mut state, toggle.clone());
        assert_eq!(shown(&state), ["ACME-1"]);
        assert_eq!(state.linear_filters().projects[0].id, "site");
        assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
        act(&mut state, toggle.clone());
        assert_eq!(shown(&state), ["ACME-1", "ACME-2"]);
        act(&mut state, toggle);
        act(&mut state, LinearAction::ToggleReady);
        act(&mut state, LinearAction::ClearFilters);
        assert!(!state.features.linear.ready_only);
        assert_eq!(shown(&state).len(), 2);
    }

    #[test]
    fn ready_hides_blocked_issues() {
        let mut state = live();
        state.linear_issues[1].relations = vec![roger_protocol::LinearIssueRelation {
            id: "r1".into(),
            relation_type: "blocked_by".into(),
            issue_identifier: "ACME-1".into(),
            ..Default::default()
        }];
        act(&mut state, LinearAction::ToggleReady);
        assert_eq!(shown(&state), ["ACME-1"]);
        act(&mut state, LinearAction::ToggleReady);
        assert_eq!(shown(&state).len(), 2);
    }

    #[test]
    fn a_group_and_the_pane_stay_as_they_were_left() {
        let mut state = live();
        act(
            &mut state,
            LinearAction::SetGroupExpanded {
                key: "todo".into(),
                expanded: false,
            },
        );
        assert_eq!(
            state.prefs.linear_pane.group_overrides.get("todo"),
            Some(&false)
        );
        assert!(state.linear_pane_shown(true));
        assert!(!state.linear_pane_shown(false));
        act(&mut state, LinearAction::SetPaneCollapsed(true));
        assert!(!state.linear_pane_shown(true));
        assert!(state.take_effects().contains(&BackendEffect::SavePrefs));

        state.now_ms += REFRESH_MS;
        let effect = act(&mut state, LinearAction::SetPaneCollapsed(false));
        assert!(state.linear_pane_shown(true));
        let mut effects = state.take_effects();
        effects.extend(effect);
        assert_eq!(sent(&effects), [assigned(LinearIssueScope::Me)]);
    }

    #[test]
    fn searching_takes_only_the_answer_for_what_is_typed() {
        let mut state = live();
        let effect = act(&mut state, LinearAction::Search("retry ".into())).unwrap();
        let search = LinearCommand::Search {
            q: Some("retry".into()),
            status: None,
        };
        assert_eq!(command(&effect), Some(&search));
        act(&mut state, LinearAction::Search("retrying".into()));
        let reply = LinearIssuesResponse {
            issues: vec![LinearIssue::default()],
        };
        answer(&mut state, search, LinearReply::Search(Box::new(reply)));
        assert!(state.features.linear.search_results.is_empty());
        assert_eq!(act(&mut state, LinearAction::Search(" ".into())), None);
    }

    #[test]
    fn opening_an_issue_reads_it_and_anchors_the_details_to_its_row() {
        let mut state = live();
        let effect = act(&mut state, LinearAction::OpenIssue("lin-2".into()));
        assert_eq!(
            effect,
            Some(BackendEffect::Ui(UiCommand::TogglePopover {
                id: LINEAR_ISSUE_POPOVER.into(),
                anchor: AnchorTo::Node("linear-issue-acme-2".into()),
            }))
        );
        let read = LinearCommand::Issue {
            id: "ACME-2".into(),
        };
        assert_eq!(sent(&state.take_effects()), std::slice::from_ref(&read));
        fail(&mut state, read.clone(), None);
        assert!(state.load_error(read.clone()).is_some());
        assert!(state.status_toast.is_none());

        act(&mut state, LinearAction::OpenIssue("lin-2".into()));
        let detail = LinearIssueResponse {
            issue: LinearIssue {
                id: "lin-2".into(),
                identifier: "ACME-2".into(),
                description: "Uploads stop".into(),
                ..Default::default()
            },
        };
        answer(&mut state, read, LinearReply::Issue(Box::new(detail)));
        assert_eq!(
            state.features.linear.issues["lin-2"].description,
            "Uploads stop"
        );
    }

    #[test]
    fn start_attaches_the_issue_once_and_moves_to_the_launcher() {
        let mut state = live();
        assert_eq!(act(&mut state, LinearAction::Start("lin-1".into())), None);
        let context = |state: &AppState| {
            state.features.composer.extras[LAUNCHER_DRAFT]
                .context
                .clone()
        };
        assert_eq!(context(&state).len(), 1);
        assert_eq!(context(&state)[0].ref_id, "ACME-1");
        let effects = state.take_effects();
        let requests: Vec<_> = effects
            .iter()
            .filter(|effect| matches!(effect, BackendEffect::Ui(_)))
            .collect();
        let focus = BackendEffect::Ui(UiCommand::Focus {
            id: LAUNCHER_FIELD.into(),
        });
        assert_eq!(requests, [&close_popover(LINEAR_ISSUE_POPOVER), &focus]);
        assert_eq!(
            sent(&effects),
            [LinearCommand::Issue {
                id: "ACME-1".into()
            }]
        );

        act(&mut state, LinearAction::Start("lin-1".into()));
        assert_eq!(context(&state).len(), 1);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("ACME-1 is already attached")
        );
        assert_eq!(act(&mut state, LinearAction::Start("gone".into())), None);
    }

    #[test]
    fn a_linked_row_opens_its_thread() {
        let mut state = live();
        state.tasks = vec![OrchTask {
            id: "t1".into(),
            title: "ACME-1".into(),
            ..Default::default()
        }];
        state.linear_pane_open = true;
        act(&mut state, LinearAction::OpenThread("t1".into()));
        assert!(!state.linear_pane_open);
        assert_eq!(state.selected_task_id.as_deref(), Some("t1"));
    }

    #[test]
    fn statuses_are_watched_while_something_shows_them() {
        let mut state = live();
        act(
            &mut state,
            LinearAction::WatchStatuses(vec!["ACME-1".into()]),
        );
        assert_eq!(state.features.linear.watched, ["ACME-1"]);
        state.now_ms += 1_000;
        state.poll_linear();
        let sent = sent(&state.take_effects());
        assert!(sent.contains(&LinearCommand::StatusRefs {
            refs: vec!["ACME-1".into()]
        }));
        act(&mut state, LinearAction::WatchStatuses(Vec::new()));
        assert!(state.features.linear.watched.is_empty());
    }

    fn candidate(number: u8, readiness: TicketReadiness) -> TicketWaveCandidate {
        TicketWaveCandidate {
            identifier: format!("ACME-{number}"),
            id: format!("lin-{number}"),
            title: format!("Ticket {number}"),
            readiness,
            priority: i64::from(number),
            target_project_id: Some("web".into()),
            ..Default::default()
        }
    }

    fn wave() -> TicketWaveResponse {
        let mut candidates: Vec<_> = (1..=5)
            .map(|number| candidate(number, TicketReadiness::Ready))
            .collect();
        candidates.push(candidate(6, TicketReadiness::Staged));
        candidates.push(candidate(7, TicketReadiness::BlockedInLinear));
        candidates.push(candidate(8, TicketReadiness::Held));
        TicketWaveResponse {
            configured: true,
            candidates,
            ..Default::default()
        }
    }

    fn waves(scope: LinearIssueScope) -> LinearCommand {
        LinearCommand::TicketWaves {
            assignee: Some(scope),
            force: true,
        }
    }

    fn with_wave(free: u32) -> AppState {
        let mut state = live();
        state.compute = Some(ComputeSnapshot {
            max_concurrent_tasks: free,
            ..Default::default()
        });
        let effect = act(&mut state, LinearAction::OpenWave).unwrap();
        assert_eq!(command(&effect), Some(&waves(LinearIssueScope::Me)));
        answer(
            &mut state,
            waves(LinearIssueScope::Me),
            LinearReply::TicketWaves(Box::new(wave())),
        );
        state
    }

    fn identifiers(state: &AppState) -> Vec<String> {
        let items = state.wave_spawn_items();
        items.into_iter().map(|item| item.identifier).collect()
    }

    #[test]
    fn a_wave_starts_with_as_many_ready_tickets_ticked_as_there_are_slots() {
        assert_eq!(identifiers(&with_wave(2)), ["ACME-1", "ACME-2"]);
        assert_eq!(identifiers(&with_wave(10)).len(), MAX_PRESELECTED);
    }

    #[test]
    fn the_wave_queues_exactly_the_ticked_tickets_and_only_once() {
        let mut state = with_wave(2);
        for action in [
            LinearAction::ToggleTicket("ACME-2".into()),
            LinearAction::ToggleTicket("ACME-6".into()),
            LinearAction::ToggleExtraThread("ACME-8".into()),
            LinearAction::ToggleSerializeRelated,
        ] {
            act(&mut state, action);
        }
        // why: a blocked ticket has no checkbox, so ticking it must start nothing.
        act(&mut state, LinearAction::ToggleTicket("ACME-7".into()));
        let items = state.wave_spawn_items();
        assert_eq!(identifiers(&state), ["ACME-1", "ACME-6", "ACME-8"]);
        assert_eq!(
            items.iter().map(|i| i.allow_multiple).collect::<Vec<_>>(),
            [false, false, true]
        );
        assert!(items.iter().all(|i| i.project_id.as_deref() == Some("web")));

        let queue = LinearAction::QueueWave {
            items: items.clone(),
            serialize_related: state.features.linear.wave.serialize_related,
        };
        let effect = act(&mut state, queue.clone()).unwrap();
        assert_eq!(
            command(&effect),
            Some(&LinearCommand::SpawnTickets {
                body: TicketBatchSpawnRequest {
                    items,
                    serialize_related: Some(false),
                }
            })
        );
        assert_eq!(act(&mut state, queue), None);
        act(&mut state, LinearAction::ToggleTicket("ACME-1".into()));
        assert_eq!(identifiers(&state).len(), 3);
    }

    #[test]
    fn an_empty_selection_or_a_read_only_window_queues_nothing() {
        let mut state = with_wave(2);
        let empty = LinearAction::QueueWave {
            items: Vec::new(),
            serialize_related: true,
        };
        assert_eq!(act(&mut state, empty), None);
        state.read_only = true;
        let queue = LinearAction::QueueWave {
            items: state.wave_spawn_items(),
            serialize_related: true,
        };
        assert_eq!(act(&mut state, queue), None);
        assert!(!state.features.linear.wave.manager.is_spawning);
    }

    fn spawned(number: u8) -> TicketBatchSpawnedTask {
        TicketBatchSpawnedTask {
            identifier: format!("ACME-{number}"),
            ..Default::default()
        }
    }

    fn queued(state: &mut AppState, batch: TicketBatchSpawnResponse) {
        let body = TicketBatchSpawnRequest {
            items: state.wave_spawn_items(),
            serialize_related: Some(true),
        };
        act(
            state,
            LinearAction::QueueWave {
                items: body.items.clone(),
                serialize_related: true,
            },
        );
        state.take_effects();
        answer(
            state,
            LinearCommand::SpawnTickets { body },
            LinearReply::SpawnTickets(Box::new(batch)),
        );
    }

    #[test]
    fn a_started_wave_closes_the_card_and_says_what_was_skipped() {
        let mut state = with_wave(2);
        queued(
            &mut state,
            TicketBatchSpawnResponse {
                spawned: vec![spawned(1)],
                skipped: vec![TicketBatchSkippedItem {
                    identifier: "ACME-2".into(),
                    reason: "already has a thread".into(),
                }],
            },
        );
        assert!(!state.features.linear.wave.manager.is_card_open);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Queued 1 ticket (1 skipped)")
        );
        assert!(state
            .take_effects()
            .contains(&BackendEffect::RefreshBootstrap));
    }

    #[test]
    fn a_wave_that_started_nothing_stays_open_and_reads_again() {
        let mut state = with_wave(2);
        queued(
            &mut state,
            TicketBatchSpawnResponse {
                spawned: Vec::new(),
                skipped: vec![TicketBatchSkippedItem {
                    identifier: "ACME-1".into(),
                    reason: "no project".into(),
                }],
            },
        );
        assert!(state.features.linear.wave.manager.is_card_open);
        assert!(!state.features.linear.wave.manager.is_spawning);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Skipped 1 ticket: no project")
        );
        assert!(sent(&state.take_effects()).contains(&waves(LinearIssueScope::Me)));
    }

    #[test]
    fn a_failed_queue_or_read_is_said_on_the_card() {
        let mut state = with_wave(2);
        let body = TicketBatchSpawnRequest {
            items: state.wave_spawn_items(),
            serialize_related: Some(true),
        };
        act(
            &mut state,
            LinearAction::QueueWave {
                items: body.items.clone(),
                serialize_related: true,
            },
        );
        fail(&mut state, LinearCommand::SpawnTickets { body }, None);
        let manager = &state.features.linear.wave.manager;
        assert_eq!(manager.error.as_deref(), Some("Linear said no"));
        assert!(!manager.is_spawning);
        assert!(manager.is_card_open);
        assert!(state.status_toast.is_some());

        act(&mut state, LinearAction::RefreshWave);
        assert!(state.features.linear.wave.manager.is_loading);
        fail(&mut state, waves(LinearIssueScope::Me), None);
        let manager = &state.features.linear.wave.manager;
        assert!(!manager.is_loading);
        assert!(manager.wave.is_some());
        act(&mut state, LinearAction::CloseWave);
        assert!(!state.features.linear.wave.manager.is_card_open);
    }

    #[test]
    fn a_refresh_keeps_the_ticks_unless_the_wave_changed() {
        let mut state = with_wave(2);
        act(&mut state, LinearAction::ToggleTicket("ACME-2".into()));
        act(&mut state, LinearAction::RefreshWave);
        answer(
            &mut state,
            waves(LinearIssueScope::Me),
            LinearReply::TicketWaves(Box::new(wave())),
        );
        assert_eq!(identifiers(&state), ["ACME-1"]);

        let mut changed = wave();
        changed.candidates.remove(0);
        act(&mut state, LinearAction::RefreshWave);
        answer(
            &mut state,
            waves(LinearIssueScope::Me),
            LinearReply::TicketWaves(Box::new(changed)),
        );
        assert_eq!(identifiers(&state), ["ACME-2", "ACME-3"]);
    }

    #[test]
    fn the_folded_sections_open_and_close() {
        let mut state = with_wave(2);
        act(
            &mut state,
            LinearAction::ToggleWaveSection(WaveSection::Blocked),
        );
        act(
            &mut state,
            LinearAction::ToggleWaveSection(WaveSection::Held),
        );
        let card = &state.features.linear.wave;
        assert!(card.blocked_open && card.held_open);
    }

    #[test]
    fn a_wave_needs_a_backend() {
        let mut state = AppState::demo();
        assert_eq!(
            state.apply_action(UiAction::from(LinearAction::OpenWave)),
            None
        );
        let manager = &state.features.linear.wave.manager;
        assert_eq!(
            manager.error.as_deref(),
            Some("Suggested waves need a running backend.")
        );
        assert!(!manager.is_loading);
    }

    #[test]
    fn the_autopilot_switch_saves_only_the_ticket_manager_setting() {
        let mut state = live();
        for on in [true, false] {
            let toggle = UiAction::ToggleSettingBool("perf_auto_pilot".into());
            let Some(BackendEffect::Api(command)) = state.apply_action(toggle) else {
                panic!("nothing was saved");
            };
            let ApiCommand::Settings(SettingsCommand::Patch { patch }) = *command else {
                panic!("not a settings save: {command:?}");
            };
            assert_eq!(patch, json!({ "ticket_manager_autopilot": on }));
        }
    }

    #[test]
    fn external_status_fetches_or_clears_the_linear_workspace() {
        let mut state = live();
        let mut configured = roger_protocol::ExternalIntegrationsStatus::default();
        configured.linear.configured = true;
        state.apply_response(
            &ApiCommand::Settings(SettingsCommand::ExternalStatus {}),
            ApiResponse::Settings(roger_protocol::SettingsReply::ExternalStatus(Box::new(
                configured,
            ))),
        );
        assert_eq!(sent(&state.take_effects()), [LinearCommand::Workspace {}]);

        answer(
            &mut state,
            LinearCommand::Workspace {},
            LinearReply::Workspace(Box::new(LinearWorkspace {
                url_key: "acme".into(),
                team_keys: vec!["ENG".into()],
            })),
        );
        assert!(state.features.linear.workspace.is_some());

        let unconfigured = roger_protocol::ExternalIntegrationsStatus::default();
        state.apply_response(
            &ApiCommand::Settings(SettingsCommand::ExternalStatus {}),
            ApiResponse::Settings(roger_protocol::SettingsReply::ExternalStatus(Box::new(
                unconfigured,
            ))),
        );
        assert!(state.features.linear.workspace.is_none());
    }
}
