use crate::logic::integrations::mcp_setup::setup_name;
use crate::logic::review::review_card::{
    has_pending_merge_push_error, is_reviewable_status, is_task_closed_or_merging,
};
use crate::logic::threads::failed_cards::{dismiss_timestamp, failed_deck_candidates};
use crate::logic::threads::subthreads::parent_of;
use crate::logic::threads::thread_blocking::is_thread_blocked;
use crate::features::cards::OnSuccess;
use crate::{AppState, BackendEffect};
use roger_core::{McpCardAction, ResultsAction};
use roger_protocol::{DecisionCommand, OrchTask, OrchTaskStatus};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const CHAT_CARD_ID: &str = "standalone_chat";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeckCardKind {
    Chat,
    Reply,
    McpSetup,
    Results,
    Plan,
    Decision,
    Permission,
    Approval,
    Review,
    Audit,
    Failed,
    Blocked,
}

impl DeckCardKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Reply => "Reply",
            Self::McpSetup => "MCP setup",
            Self::Results => "Results",
            Self::Plan => "Plan",
            Self::Decision => "Decision",
            Self::Permission => "Permission",
            Self::Approval => "Approval",
            Self::Review => "Review",
            Self::Audit => "Audit",
            Self::Failed => "Failed",
            Self::Blocked => "Blocked",
        }
    }

    fn sort_rank(self) -> u8 {
        match self {
            Self::Chat => 0,
            Self::Reply => 1,
            Self::McpSetup => 2,
            Self::Results | Self::Plan | Self::Decision => 3,
            Self::Permission => 4,
            Self::Approval => 5,
            Self::Review | Self::Audit => 6,
            Self::Failed => 7,
            Self::Blocked => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckAsk {
    pub parent_id: String,
    pub waiting: Vec<(String, DeckCardKind)>,
}

type Entry = (u8, i64, String, String, DeckCard);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckCard {
    pub id: String,
    pub kind: DeckCardKind,
    pub task_id: String,
    pub ticket_number: i64,
    pub decision_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
    pub ask: Option<DeckAsk>,
}

impl DeckCard {
    pub fn task_ids(&self) -> impl Iterator<Item = &str> {
        let asked = self.ask.iter().flat_map(|ask| &ask.waiting);
        std::iter::once(self.task_id.as_str()).chain(asked.map(|(task_id, _)| task_id.as_str()))
    }
}

impl AppState {
    pub fn deck_cards(&self) -> Vec<DeckCard> {
        let task_map: HashMap<&str, &OrchTask> =
            self.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        let acknowledged: HashSet<&str> = self
            .prefs
            .acknowledged_task_ids
            .iter()
            .map(String::as_str)
            .collect();
        let mut waiting_for_answer: HashSet<&str> = HashSet::new();
        let mut entries: Vec<Entry> = Vec::new();

        for decision in &self.decisions {
            if decision.status != "pending" {
                continue;
            }
            let task = task_map.get(decision.task_id.as_str()).copied();
            // why: stale pending plan/decision cards must not pull live or blocked threads into the deck.
            if !decision.is_version_choice()
                && task.is_some_and(|t| is_thread_blocked(t) || t.status.is_live())
            {
                continue;
            }
            let kind = match decision.kind.as_str() {
                "plan" => DeckCardKind::Plan,
                "decision" | "versions" => DeckCardKind::Decision,
                // why: a question or plan from the same thread is answered before its results.
                "results" if task.is_some() && !self.has_other_decision(&decision.task_id) => {
                    DeckCardKind::Results
                }
                _ => continue,
            };
            waiting_for_answer.insert(&decision.task_id);
            let ticket_number = task.map_or(0, |t| t.ticket_number);
            let title = if !decision.title.is_empty() {
                decision.title.clone()
            } else {
                task.map(|t| t.title.clone()).unwrap_or_default()
            };
            let subtitle = if !decision.question.is_empty() {
                decision.question.clone()
            } else {
                task.map(|t| t.title.clone()).unwrap_or_default()
            };
            let summary = if !decision.summary.is_empty() {
                decision.summary.clone()
            } else {
                task.map(|t| t.latest_summary.clone()).unwrap_or_default()
            };

            let card = DeckCard {
                id: decision.id.clone(),
                kind,
                task_id: decision.task_id.clone(),
                ticket_number,
                decision_id: Some(decision.id.clone()),
                title,
                subtitle,
                summary,
                ask: None,
            };
            entries.push((
                kind.sort_rank(),
                ticket_number,
                decision.created_at.clone(),
                decision.id.clone(),
                card,
            ));
        }

        let thread_of = |chat_id: &str, request_id: &str| -> Option<&OrchTask> {
            task_map.get(chat_id).copied().or_else(|| {
                let thread = self.features.cards.request_threads.get(request_id)?;
                task_map.get(thread.as_str()).copied()
            })
        };
        let permissions = self.pending_permissions.iter().map(|request| {
            (
                DeckCardKind::Permission,
                thread_of(&request.chat_id, &request.id),
                request.id.as_str(),
                request.title.as_str(),
                request.created_at.as_str(),
            )
        });
        let approvals = self.waiting_approvals().map(|approval| {
            let chat_id = approval.chat_id.as_deref().unwrap_or_default();
            (
                DeckCardKind::Approval,
                thread_of(chat_id, &approval.id),
                approval.id.as_str(),
                approval.summary.as_str(),
                approval.created_at.as_str(),
            )
        });
        let mut asking: HashSet<&str> = HashSet::new();
        for (kind, task, request_id, title, created_at) in permissions.chain(approvals) {
            if let Some(task) = task {
                asking.insert(&task.id);
                // why: only the demo may put a request aside. A live thread stays stuck on it.
                if self.connection.is_demo() && acknowledged.contains(task.id.as_str()) {
                    continue;
                }
            }
            let prefix = match kind {
                DeckCardKind::Approval => "approval",
                _ => "permission",
            };
            let card_id = format!("{prefix}:{request_id}");
            let ticket_number = task.map_or(0, |t| t.ticket_number);
            let card = DeckCard {
                id: card_id.clone(),
                kind,
                task_id: task.map(|t| t.id.clone()).unwrap_or_default(),
                ticket_number,
                decision_id: None,
                title: task.map_or(title, |t| t.title.as_str()).to_string(),
                subtitle: title.to_string(),
                summary: task.map(|t| t.latest_summary.clone()).unwrap_or_default(),
                ask: None,
            };
            entries.push((
                kind.sort_rank(),
                ticket_number,
                created_at.to_string(),
                card_id,
                card,
            ));
        }

        share_parent_cards(&mut entries, &task_map);

        for task in &self.tasks {
            let hidden = acknowledged.contains(task.id.as_str());
            if task.status == OrchTaskStatus::NeedsApproval || asking.contains(task.id.as_str()) {
                continue;
            }
            let is_subthread = task
                .parent_task_id
                .as_deref()
                .is_some_and(|parent| task_map.contains_key(parent));
            // why: a sub-thread's result is judged on its parent's card.
            if hidden
                || is_subthread
                || is_thread_blocked(task)
                || !is_reviewable_status(task.status)
                || is_task_closed_or_merging(task)
                || waiting_for_answer.contains(task.id.as_str())
            {
                continue;
            }
            let is_audit_candidate = task.status == OrchTaskStatus::Completed
                && !task.changed_code
                && !has_pending_merge_push_error(task);
            if is_audit_candidate {
                let card_id = format!("audit:{}", task.id);
                let card = DeckCard {
                    id: card_id.clone(),
                    kind: DeckCardKind::Audit,
                    task_id: task.id.clone(),
                    ticket_number: task.ticket_number,
                    decision_id: None,
                    title: task.title.clone(),
                    subtitle: "Read-only".to_string(),
                    summary: task.latest_summary.clone(),
                    ask: None,
                };
                entries.push((
                    DeckCardKind::Audit.sort_rank(),
                    task.ticket_number,
                    task.created_at.clone(),
                    card_id,
                    card,
                ));
                continue;
            }
            let card_id = format!("review:{}", task.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::Review,
                task_id: task.id.clone(),
                ticket_number: task.ticket_number,
                decision_id: None,
                title: task.title.clone(),
                subtitle: task.branch.clone().unwrap_or_else(|| match task.status {
                    OrchTaskStatus::Completed => "Completed".to_string(),
                    OrchTaskStatus::Testing => "Running checks".to_string(),
                    _ => "Ready to ship".to_string(),
                }),
                summary: task.latest_summary.clone(),
                ask: None,
            };
            entries.push((
                DeckCardKind::Review.sort_rank(),
                task.ticket_number,
                task.created_at.clone(),
                card_id,
                card,
            ));
        }

        let known_task_ids: HashSet<&str> = self.every_task().map(|t| t.id.as_str()).collect();
        for task in failed_deck_candidates(
            self.tasks.iter().chain(&self.failed_tasks),
            &known_task_ids,
            &acknowledged,
            &self.prefs.dismissed_ended_tasks,
            self.now_ms,
        ) {
            let card_id = format!("failed:{}", task.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::Failed,
                task_id: task.id.clone(),
                ticket_number: task.ticket_number,
                decision_id: None,
                title: task.title.clone(),
                subtitle: task
                    .error
                    .clone()
                    .unwrap_or_else(|| "Failed".to_string()),
                summary: task.latest_summary.clone(),
                ask: None,
            };
            entries.push((
                DeckCardKind::Failed.sort_rank(),
                task.ticket_number,
                task.updated_at.clone(),
                card_id,
                card,
            ));
        }

        if let Some(blocked_id) = &self.blocked_card_task_id {
            if let Some(task) = task_map.get(blocked_id.as_str()).copied() {
                let card_id = format!("blocked:{}", task.id);
                let card = DeckCard {
                    id: card_id.clone(),
                    kind: DeckCardKind::Blocked,
                    task_id: task.id.clone(),
                    ticket_number: task.ticket_number,
                    decision_id: None,
                    title: task.title.clone(),
                    subtitle: task
                        .block_note
                        .clone()
                        .unwrap_or_else(|| "Waiting for blocker".to_string()),
                    summary: task.goal.clone(),
                    ask: None,
                };
                entries.push((
                    DeckCardKind::Blocked.sort_rank(),
                    task.ticket_number,
                    task.created_at.clone(),
                    card_id,
                    card,
                ));
            }
        }

        if self.features.chats.standalone_open {
            let title = self.active_standalone_chat().map(|chat| chat.title.clone());
            let card = DeckCard {
                ask: None,
                id: CHAT_CARD_ID.to_string(),
                kind: DeckCardKind::Chat,
                task_id: String::new(),
                ticket_number: 0,
                decision_id: None,
                title: title.unwrap_or_else(|| DeckCardKind::Chat.label().to_string()),
                subtitle: DeckCardKind::Chat.label().to_string(),
                summary: String::new(),
            };
            let rank = DeckCardKind::Chat.sort_rank();
            entries.push((rank, 0, String::new(), card.id.clone(), card));
        }

        for (at, reply) in (0_i64..).zip(&self.features.cards.reply_cards) {
            let card_id = format!("reply:{}", reply.id);
            let prompt = reply.turns.first().map_or("", |turn| &turn.prompt_text);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::Reply,
                task_id: String::new(),
                ticket_number: 0,
                decision_id: None,
                title: prompt.to_string(),
                subtitle: DeckCardKind::Reply.label().to_string(),
                summary: String::new(),
                ask: None,
            };
            entries.push((
                DeckCardKind::Reply.sort_rank(),
                at,
                String::new(),
                card_id,
                card,
            ));
        }

        for (at, setup) in (0_i64..).zip(&self.features.settings.mcp_setups) {
            let card_id = format!("mcp_setup:{}", setup.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::McpSetup,
                task_id: String::new(),
                ticket_number: 0,
                decision_id: None,
                title: setup_name(setup).to_string(),
                subtitle: DeckCardKind::McpSetup.label().to_string(),
                summary: String::new(),
                ask: None,
            };
            entries.push((
                DeckCardKind::McpSetup.sort_rank(),
                at,
                String::new(),
                card_id,
                card,
            ));
        }

        entries.sort_by_key(|a| a.0);

        entries.into_iter().map(|(_, _, _, _, card)| card).collect()
    }

    /// why: a shared card stands for the parent thread, whose sub-thread is only asking.
    pub fn card_thread(&self, card: &DeckCard) -> Option<&OrchTask> {
        let id = card
            .ask
            .as_ref()
            .map_or(&card.task_id, |ask| &ask.parent_id);
        self.task_by_id(id)
    }

    fn has_other_decision(&self, task_id: &str) -> bool {
        self.decisions.iter().any(|other| {
            other.task_id == task_id
                && other.status == "pending"
                && other.kind != "results"
                && !other.is_version_choice()
        })
    }

    pub fn selected_deck_card(&self) -> Option<DeckCard> {
        let cards = self.deck_cards();
        if cards.is_empty() {
            return None;
        }
        let idx = self.selected_deck_index.min(cards.len() - 1);
        cards.into_iter().nth(idx)
    }

    pub fn clamp_deck_selection(&mut self) {
        let cards = self.deck_cards();
        if cards.is_empty() {
            self.selected_deck_index = 0;
        } else if self.selected_deck_index >= cards.len() {
            self.selected_deck_index = cards.len() - 1;
        }
    }

    pub(crate) fn sync_task_to_selected_deck(&mut self) {
        let cards = self.deck_cards();
        if cards.is_empty() {
            self.selected_deck_index = 0;
            return;
        }
        let idx = self.selected_deck_index.min(cards.len() - 1);
        self.selected_deck_index = idx;
        self.selected_task_id = Some(cards[idx].task_id.clone());
    }

    /// Returns IDs of tasks that need user attention, excluding live tasks with stale
    /// pending plan/decision cards.
    pub fn needs_attention_task_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        let mut push_unique = |tid: String| {
            if !ids.contains(&tid) {
                ids.push(tid);
            }
        };
        for task in &self.tasks {
            if is_thread_blocked(task) {
                continue;
            }
            if matches!(
                task.status,
                OrchTaskStatus::NeedsDecision
                    | OrchTaskStatus::NeedsApproval
                    | OrchTaskStatus::ReadyToShip
            ) || (task.status == OrchTaskStatus::Completed
                && task.merged_at.is_none()
                && task.acknowledged_at.is_none())
            {
                push_unique(task.id.clone());
            }
        }
        for decision in &self.decisions {
            if decision.status != "pending" {
                continue;
            }
            let task = self.task_by_id(&decision.task_id);
            if !decision.is_version_choice()
                && task.is_some_and(|t| is_thread_blocked(t) || t.status.is_live())
            {
                continue;
            }
            push_unique(decision.task_id.clone());
        }
        ids
    }

    pub(crate) fn restore_dismissed_task(&mut self, task_id: &str) {
        self.unacknowledge_task(task_id);
        let Some(index) = self.dismissed_deck_keys.iter().position(|k| k == task_id) else {
            return;
        };
        self.dismissed_deck_keys.remove(index);
        for decision in &mut self.decisions {
            if decision.task_id == task_id && decision.status == "dismissed" {
                decision.status = "pending".to_string();
            }
        }
    }

    pub(crate) fn dismiss_deck_card(&mut self, card_id: String) -> Option<BackendEffect> {
        let card = self.deck_cards().into_iter().find(|c| c.id == card_id)?;
        let waiting = self.decisions.iter().any(|d| {
            d.task_id == card.task_id
                && d.status == "pending"
                && Some(&d.id) != card.decision_id.as_ref()
        });
        let picks_version = card
            .decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id))
            .is_some_and(|decision| decision.is_version_choice());
        let notice = match card.kind {
            _ if picks_version => "Card dismissed — nothing was changed",
            DeckCardKind::Plan if !waiting => "Plan dismissed — thread closed",
            DeckCardKind::Decision if !waiting => "Decision dismissed — thread cancelled",
            _ => "Card dismissed",
        };
        let mut effect = None;
        match (card.kind, card.decision_id) {
            (DeckCardKind::Blocked, _) => self.blocked_card_task_id = None,
            (DeckCardKind::Failed, _) => {
                let dismissed_at = dismiss_timestamp(self.now_ms, self.task_by_id(&card.task_id));
                let task_id = card.task_id.clone();
                self.edit_prefs(|prefs| {
                    prefs.dismissed_ended_tasks.insert(task_id, dismissed_at);
                });
                self.set_info_toast(notice);
            }
            (DeckCardKind::McpSetup, _) => {
                return self
                    .apply_mcp_card(card.id.strip_prefix("mcp_setup:")?, McpCardAction::Dismiss);
            }
            (DeckCardKind::Chat, _) => {
                self.close_chat_card();
                return None;
            }
            (DeckCardKind::Reply, _) => {
                self.dismiss_reply_card(card.id.strip_prefix("reply:")?);
                return None;
            }
            // why: closing results drops work, so the card asks first.
            (DeckCardKind::Results, Some(decision_id)) => {
                return self.apply_results(ResultsAction::ConfirmClose {
                    decision_id,
                    confirming: true,
                });
            }
            (_, Some(decision_id)) => {
                if self.connection.is_demo() {
                    self.dismissed_deck_keys.push(card.task_id.clone());
                    self.set_info_toast(notice);
                } else {
                    let command = DecisionCommand::Dismiss {
                        decision_id: decision_id.clone(),
                    };
                    effect = self.request_then(command, OnSuccess::notice(notice.to_string()));
                    effect.as_ref()?;
                }
                let decision = self.decisions.iter_mut().find(|d| d.id == decision_id);
                if let Some(decision) = decision {
                    decision.status = "dismissed".to_string();
                }
            }
            (DeckCardKind::Permission | DeckCardKind::Approval, None)
                if !self.connection.is_demo() =>
            {
                self.set_info_toast("Answer the request to close this card");
                return None;
            }
            _ => {
                self.acknowledge_task(&card.task_id);
                self.set_info_toast(notice);
            }
        }
        self.fold_catch_up(&card.task_id);
        self.plan_step = 0;
        self.close_card_menus();
        self.sync_task_to_selected_deck();
        effect
    }

    pub(crate) fn close_card_menus(&mut self) {
        self.action_in_repo_menu_open = false;
        self.audit_target_repo_menu_open = false;
        self.audit_target_project_override = None;
    }
}

fn share_parent_cards(entries: &mut Vec<Entry>, task_map: &HashMap<&str, &OrchTask>) {
    let mut shared: HashMap<&str, usize> = HashMap::new();
    let mut kept: Vec<Entry> = Vec::with_capacity(entries.len());
    for mut entry in entries.drain(..) {
        let parent = task_map
            .get(entry.4.task_id.as_str())
            .and_then(|task| parent_of(task, |id| task_map.get(id).copied()));
        let Some(parent) = parent.filter(|_| entry.4.kind != DeckCardKind::Results) else {
            kept.push(entry);
            continue;
        };
        let asked = (entry.4.task_id.clone(), entry.4.kind);
        if let Some(&at) = shared.get(parent.id.as_str()) {
            if let Some(ask) = &mut kept[at].4.ask {
                ask.waiting.push(asked);
            }
            continue;
        }
        shared.insert(&parent.id, kept.len());
        entry.1 = parent.ticket_number;
        entry.4.ticket_number = parent.ticket_number;
        entry.4.ask = Some(DeckAsk {
            parent_id: parent.id.clone(),
            waiting: vec![asked],
        });
        kept.push(entry);
    }
    *entries = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_protocol::OrchDecision;

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        let thread = |id: &str, title: &str, ticket_number, parent: Option<&str>| OrchTask {
            id: id.into(),
            title: title.into(),
            ticket_number,
            parent_task_id: parent.map(str::to_string),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        };
        state.tasks = vec![
            thread("parent", "Compare logins", 7, None),
            thread("sessions", "A: Sessions", 8, Some("parent")),
            thread("oauth", "B: OAuth", 9, Some("parent")),
        ];
        state.decisions = ["sessions", "oauth"]
            .into_iter()
            .map(|task| OrchDecision {
                id: format!("decision-{task}"),
                task_id: task.into(),
                kind: "decision".into(),
                status: "pending".into(),
                created_at: format!("2026-12-26T09:00:00Z-{task}"),
                ..Default::default()
            })
            .collect();
        state
    }

    #[test]
    fn questions_from_the_sub_threads_of_one_parent_share_a_card() {
        let mut state = live();
        let cards = state.deck_cards();
        assert_eq!(cards.len(), 1);
        let shown = &cards[0];
        assert_eq!(
            state.card_thread(shown).map(|t| t.id.as_str()),
            Some("parent")
        );
        assert_eq!(shown.ticket_number, 7);
        let waiting: Vec<_> = shown
            .ask
            .iter()
            .flat_map(|ask| &ask.waiting)
            .map(|(task_id, _)| task_id.as_str())
            .collect();
        assert_eq!(waiting.len(), 2);
        assert_eq!(waiting[0], shown.task_id);

        let answered = state
            .decisions
            .iter_mut()
            .find(|d| d.task_id == shown.task_id);
        answered.expect("the shown question").status = "resolved".into();
        let next = state.deck_cards();
        assert_eq!(next.len(), 1);
        assert_ne!(next[0].id, shown.id);
        assert_eq!(next[0].ask.as_ref().map(|ask| ask.waiting.len()), Some(1));
    }

    #[test]
    fn a_thread_without_a_parent_keeps_its_own_card() {
        let mut state = live();
        for task in &mut state.tasks {
            task.parent_task_id = None;
        }
        let cards = state.deck_cards();
        assert_eq!(cards.len(), 2);
        assert!(cards.iter().all(|card| card.ask.is_none()));
    }

    #[test]
    fn failed_thread_sorts_after_decisions_and_reviews_and_respects_dismissal() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.now_ms = 1_798_320_000_000;
        state.tasks = vec![
            OrchTask {
                id: "dec".into(),
                title: "Pick approach".into(),
                status: OrchTaskStatus::NeedsDecision,
                ..Default::default()
            },
            OrchTask {
                id: "rev".into(),
                title: "Ship fix".into(),
                status: OrchTaskStatus::ReadyToShip,
                ..Default::default()
            },
        ];
        state.decisions = vec![OrchDecision {
            id: "d1".into(),
            task_id: "dec".into(),
            kind: "decision".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.failed_tasks = vec![OrchTask {
            id: "fail1".into(),
            title: "Rebuild newsletter".into(),
            status: OrchTaskStatus::Failed,
            error: Some("exit status 2".into()),
            updated_at: crate::clock::iso(state.now_ms - 60_000),
            ..Default::default()
        }];

        let kinds: Vec<DeckCardKind> = state.deck_cards().iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            vec![
                DeckCardKind::Decision,
                DeckCardKind::Review,
                DeckCardKind::Failed
            ]
        );

        state.apply_action(roger_core::UiAction::DismissDeckCard("failed:fail1".into()));
        let kinds_after: Vec<DeckCardKind> = state.deck_cards().iter().map(|c| c.kind).collect();
        assert_eq!(kinds_after, vec![DeckCardKind::Decision, DeckCardKind::Review]);

        state.now_ms += 120_000;
        state.apply_orch_event(roger_protocol::OrchEvent::TaskFailed {
            task_id: "fail1".into(),
            title: "Rebuild newsletter".into(),
            error: "exit status 3".into(),
        });
        let kinds_again: Vec<DeckCardKind> = state.deck_cards().iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds_again,
            vec![
                DeckCardKind::Decision,
                DeckCardKind::Review,
                DeckCardKind::Failed
            ]
        );
    }

    #[test]
    fn failed_event_never_opens_deck_or_steals_focus() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.now_ms = 1_798_320_000_000;
        state.canvas_mode = roger_core::CanvasMode::Orbit25;
        state.tasks = vec![
            OrchTask {
                id: "rev".into(),
                title: "Ship fix".into(),
                status: OrchTaskStatus::ReadyToShip,
                ..Default::default()
            },
            OrchTask {
                id: "run".into(),
                title: "Background build".into(),
                status: OrchTaskStatus::Running,
                ..Default::default()
            },
        ];

        state.apply_orch_event(roger_protocol::OrchEvent::TaskFailed {
            task_id: "run".into(),
            title: "Background build".into(),
            error: "boom".into(),
        });
        assert_eq!(state.canvas_mode, roger_core::CanvasMode::Orbit25);
        assert_eq!(state.selected_deck_index, 0);
        assert_eq!(state.deck_cards().len(), 2);
        assert_eq!(state.deck_cards()[0].kind, DeckCardKind::Review);
        assert_eq!(state.deck_cards()[1].kind, DeckCardKind::Failed);
    }

    #[test]
    fn testing_threads_follow_original_review_deck_rule() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        let testing = |id: &str| OrchTask {
            id: id.into(),
            title: id.into(),
            status: OrchTaskStatus::Testing,
            ..Default::default()
        };
        state.tasks = vec![
            testing("open_testing"),
            OrchTask {
                merge_queued: true,
                ..testing("ships_after_testing")
            },
            OrchTask {
                merge_in_progress: true,
                ..testing("merging_testing")
            },
            OrchTask {
                acknowledged_at: Some("2026-12-26T10:00:00Z".into()),
                ..testing("server_acked_testing")
            },
            testing("local_acked_testing"),
            OrchTask {
                parent_task_id: Some("parent".into()),
                ..testing("subthread_testing")
            },
            OrchTask {
                id: "parent".into(),
                title: "parent".into(),
                status: OrchTaskStatus::Running,
                ..Default::default()
            },
        ];
        state
            .prefs
            .acknowledged_task_ids
            .push("local_acked_testing".into());

        let ids: Vec<(&str, DeckCardKind)> = state
            .deck_cards()
            .into_iter()
            .map(|c| (Box::leak(c.task_id.into_boxed_str()) as &str, c.kind))
            .collect();
        assert_eq!(ids, vec![("open_testing", DeckCardKind::Review)]);
    }
}
