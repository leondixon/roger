use crate::logic::integrations::mcp_setup::setup_name;
use crate::logic::review::review_card::{
    has_pending_merge_push_error, is_reviewable_status, is_task_closed_or_merging,
};
use crate::logic::threads::failed_cards::{dismiss_timestamp, failed_deck_candidates};
use crate::logic::threads::subthreads::parent_of;
use crate::logic::threads::thread_blocking::is_thread_blocked;
use crate::logic::threads::thread_status::describe_thread_status;
use crate::features::cards::machine_run::machine_run_card_id;
use crate::features::cards::OnSuccess;
use crate::{AppState, BackendEffect};
use roger_core::{
    McpCardAction, ResultsAction, TerminalCardAction, UiAction, VaultCardAction,
    WorkerPairCardAction, WorkspaceRepoCardAction,
};
use roger_protocol::{
    DecisionCommand, MachineRunPhase, OrchTask, OrchTaskStatus, TerminalCardOrigin, VaultCardKind, VaultCardStatus,
};
use std::collections::{HashMap, HashSet};

pub const CHAT_CARD_ID: &str = "standalone_chat";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OpenedCard {
    pub task_id: String,
    pub from_canvas: roger_core::CanvasMode,
    pub from_card: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeckCardKind {
    Chat,
    Reply,
    McpSetup,
    WorkerPair,
    WorkspaceRepo,
    Terminal,
    VaultSecret,
    Results,
    MachineRun,
    Plan,
    Decision,
    Permission,
    Approval,
    Review,
    Audit,
    Failed,
    Blocked,
    Thread,
}

impl DeckCardKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Reply => "Reply",
            Self::McpSetup => "MCP setup",
            Self::WorkerPair => "Pair worker",
            Self::WorkspaceRepo => "Workspace repo",
            Self::Terminal => "Terminal",
            Self::VaultSecret => "Secret",
            Self::Results => "Results",
            Self::MachineRun => "Every machine",
            Self::Plan => "Plan",
            Self::Decision => "Decision",
            Self::Permission => "Permission",
            Self::Approval => "Approval",
            Self::Review => "Review",
            Self::Audit => "Audit",
            Self::Failed => "Failed",
            Self::Blocked => "Blocked",
            Self::Thread => "Thread",
        }
    }

    pub fn closable(self) -> bool {
        !matches!(self, Self::Permission | Self::Approval)
    }

    fn sort_rank(self) -> u8 {
        match self {
            Self::Chat => 0,
            Self::Reply => 1,
            Self::McpSetup
            | Self::WorkerPair
            | Self::WorkspaceRepo
            | Self::Terminal
            | Self::VaultSecret => 2,
            Self::Results | Self::MachineRun | Self::Plan | Self::Decision => 3,
            Self::Permission => 4,
            Self::Approval => 5,
            Self::Review | Self::Audit => 6,
            Self::Failed => 7,
            Self::Blocked => 8,
            Self::Thread => 9,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckAsk {
    pub parent_id: String,
    pub waiting: Vec<(String, DeckCardKind)>,
}

const WORKING_RUN_RANK: u8 = 10;

type Entry = (u8, i64, String, String, DeckCard);

#[derive(Debug, Clone, PartialEq, Eq)]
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
            let Some(run) = task.machine_run.as_ref() else {
                continue;
            };
            if acknowledged.contains(task.id.as_str())
                || task.status == OrchTaskStatus::Cancelled
                || is_task_closed_or_merging(task)
            {
                continue;
            }
            let rank = match run.phase {
                MachineRunPhase::Confirming => DeckCardKind::MachineRun.sort_rank(),
                // why: nothing is asked of the user until every machine is done.
                MachineRunPhase::Started if self.machines_working(run) > 0 => WORKING_RUN_RANK,
                MachineRunPhase::Started => DeckCardKind::Audit.sort_rank(),
            };
            let card_id = machine_run_card_id(&task.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::MachineRun,
                task_id: task.id.clone(),
                ticket_number: task.ticket_number,
                decision_id: None,
                title: task.title.clone(),
                subtitle: DeckCardKind::MachineRun.label().to_string(),
                summary: task.latest_summary.clone(),
                ask: None,
            };
            entries.push((
                rank,
                task.ticket_number,
                task.created_at.clone(),
                card_id,
                card,
            ));
        }

        for task in &self.tasks {
            if task.machine_run.is_some() {
                continue;
            }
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

        let opened = self
            .blocked_card_task_id
            .as_deref()
            .and_then(|id| task_map.get(id).copied());
        let stuck = self.tasks.iter().filter(|task| {
            self.is_stuck_unseen(task) && opened.is_none_or(|shown| shown.id != task.id)
        });
        for task in opened.into_iter().chain(stuck) {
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

        if let Some(thread_id) = &self.thread_card_task_id {
            let already_shown = entries
                .iter()
                .any(|(_, _, _, _, card)| card.task_ids().any(|id| id == thread_id));
            if !already_shown {
                if let Some(task) = self.task_by_id(thread_id) {
                    if task.status == OrchTaskStatus::Failed {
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
                    } else if is_thread_blocked(task) {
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
                    } else {
                        let card_id = format!("thread:{}", task.id);
                        let status = describe_thread_status(task);
                        let card = DeckCard {
                            id: card_id.clone(),
                            kind: DeckCardKind::Thread,
                            task_id: task.id.clone(),
                            ticket_number: task.ticket_number,
                            decision_id: None,
                            title: task.title.clone(),
                            subtitle: status.label.to_string(),
                            summary: task.latest_summary.clone(),
                            ask: None,
                        };
                        entries.push((
                            DeckCardKind::Thread.sort_rank(),
                            task.ticket_number,
                            task.updated_at.clone(),
                            card_id,
                            card,
                        ));
                    }
                }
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

        for (at, pair_card) in (0_i64..).zip(&self.features.settings.worker_pair_cards) {
            let card_id = format!("worker_pair:{}", pair_card.id);
            let title = if pair_card.name.trim().is_empty() {
                DeckCardKind::WorkerPair.label().to_string()
            } else {
                pair_card.name.clone()
            };
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::WorkerPair,
                task_id: String::new(),
                ticket_number: 0,
                decision_id: None,
                title,
                subtitle: DeckCardKind::WorkerPair.label().to_string(),
                summary: String::new(),
                ask: None,
            };
            entries.push((
                DeckCardKind::WorkerPair.sort_rank(),
                at,
                String::new(),
                card_id,
                card,
            ));
        }

        for (at, repo_card) in (0_i64..).zip(self.workspace_repo_cards()) {
            let card_id = format!("workspace_repo:{}", repo_card.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::WorkspaceRepo,
                task_id: String::new(),
                ticket_number: 0,
                decision_id: None,
                title: repo_card.repo.clone(),
                subtitle: DeckCardKind::WorkspaceRepo.label().to_string(),
                summary: String::new(),
                ask: None,
            };
            entries.push((
                DeckCardKind::WorkspaceRepo.sort_rank(),
                at,
                repo_card.created_at.clone(),
                card_id,
                card,
            ));
        }

        let others: Vec<DeckCard> = entries.iter().map(|(_, _, _, _, card)| card.clone()).collect();
        let asked_for = self
            .features
            .settings
            .terminal_cards
            .iter()
            .filter(|card| card.origin == TerminalCardOrigin::Agent)
            .filter(|card| !self.hosted_action_terminal(card, &others));
        for (at, term_card) in (0_i64..).zip(asked_for) {
            let card_id = format!("terminal_card:{}", term_card.id);
            let title = if term_card.machine_name.trim().is_empty() {
                DeckCardKind::Terminal.label().to_string()
            } else {
                format!("Terminal · {}", term_card.machine_name)
            };
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::Terminal,
                task_id: term_card.source_task_id.clone().unwrap_or_default(),
                ticket_number: 0,
                decision_id: None,
                title,
                subtitle: DeckCardKind::Terminal.label().to_string(),
                summary: term_card.reason.clone(),
                ask: None,
            };
            entries.push((
                DeckCardKind::Terminal.sort_rank(),
                at,
                term_card.created_at.clone(),
                card_id,
                card,
            ));
        }

        for (at, vault_card) in (0_i64..).zip(
            self.features
                .settings
                .vault_cards
                .iter()
                .filter(|c| c.status == VaultCardStatus::Pending),
        ) {
            let card_id = format!("vault_card:{}", vault_card.id);
            let title = if vault_card.key.trim().is_empty() {
                DeckCardKind::VaultSecret.label().to_string()
            } else {
                vault_card.key.clone()
            };
            let subtitle = match vault_card.kind {
                VaultCardKind::RequestSecret => "Request secret".to_string(),
                VaultCardKind::AddToVault => "Add to vault".to_string(),
                VaultCardKind::AllowStored => "Allow stored key".to_string(),
            };
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::VaultSecret,
                task_id: vault_card.task_id.clone(),
                ticket_number: 0,
                decision_id: None,
                title,
                subtitle,
                summary: vault_card.reason.clone(),
                ask: None,
            };
            entries.push((
                DeckCardKind::VaultSecret.sort_rank(),
                at,
                vault_card.created_at.clone(),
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
    fn is_stuck_unseen(&self, task: &OrchTask) -> bool {
        task.is_stuck() && !self.prefs.dismissed_ended_tasks.contains_key(&task.id)
    }

    pub fn needs_attention_task_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        let mut push_unique = |tid: String| {
            if !ids.contains(&tid) {
                ids.push(tid);
            }
        };
        for task in &self.tasks {
            if self.is_stuck_unseen(task) {
                push_unique(task.id.clone());
                continue;
            }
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

    fn has_another_question(&self, card: &DeckCard) -> bool {
        self.decisions.iter().any(|d| {
            d.task_id == card.task_id
                && d.status == "pending"
                && Some(&d.id) != card.decision_id.as_ref()
        })
    }

    fn picks_version(&self, card: &DeckCard) -> bool {
        card.decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id))
            .is_some_and(|decision| decision.is_version_choice())
    }

    pub(crate) fn ask_close(&mut self, card_id: String) -> Option<BackendEffect> {
        let cards = self.deck_cards();
        let card = cards.iter().find(|card| card.id == card_id)?;
        let ends_thread = matches!(card.kind, DeckCardKind::Plan | DeckCardKind::Decision)
            && !self.has_another_question(card)
            && !self.picks_version(card);
        if !ends_thread {
            return self.dismiss_deck_card(card_id);
        }
        self.features.cards.confirm_close = Some(card_id);
        None
    }

    pub(crate) fn dismiss_deck_card(&mut self, card_id: String) -> Option<BackendEffect> {
        self.keep_viewed_card();
        let cards = self.deck_cards();
        let index = cards.iter().position(|c| c.id == card_id)?;
        let viewed = index == self.selected_deck_index.min(cards.len() - 1);
        let card = cards.into_iter().nth(index)?;
        self.features.cards.confirm_close = None;
        let waiting = self.has_another_question(&card);
        let picks_version = self.picks_version(&card);
        let notice = match card.kind {
            _ if picks_version => "Card dismissed — nothing was changed",
            DeckCardKind::Plan if !waiting => "Plan dismissed — thread closed",
            DeckCardKind::Decision if !waiting => "Decision dismissed — thread cancelled",
            _ => "Card dismissed",
        };
        let mut effect = None;
        match (card.kind, card.decision_id) {
            (DeckCardKind::Blocked, _) => {
                if self.task_by_id(&card.task_id).is_some_and(OrchTask::is_stuck) {
                    let dismissed_at =
                        dismiss_timestamp(self.now_ms, self.task_by_id(&card.task_id));
                    let task_id = card.task_id.clone();
                    self.edit_prefs(|prefs| {
                        prefs.dismissed_ended_tasks.insert(task_id, dismissed_at);
                    });
                }
                if self.blocked_card_task_id.as_deref() == Some(card.task_id.as_str()) {
                    self.blocked_card_task_id = None;
                }
                if self.thread_card_task_id.as_deref() == Some(card.task_id.as_str()) {
                    self.thread_card_task_id = None;
                }
            }
            (DeckCardKind::Thread, _)
                if self
                    .opened_card
                    .as_ref()
                    .is_some_and(|opened| opened.task_id == card.task_id) =>
            {
                return self.close_opened_card();
            }
            (DeckCardKind::Thread, _) => {
                if self.thread_card_task_id.as_deref() == Some(card.task_id.as_str()) {
                    self.thread_card_task_id = None;
                }
            }
            (DeckCardKind::Failed, _) => {
                if self.thread_card_task_id.as_deref() == Some(card.task_id.as_str()) {
                    self.thread_card_task_id = None;
                }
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
            (DeckCardKind::WorkerPair, _) => {
                return self.apply_worker_pair_card(
                    card.id.strip_prefix("worker_pair:")?,
                    WorkerPairCardAction::Dismiss,
                );
            }
            (DeckCardKind::MachineRun, _) => {
                if !viewed {
                    self.apply_action_inner(UiAction::SelectDeckIndex(index));
                }
                return self.dismiss_machine_run(&card.task_id);
            }
            (DeckCardKind::WorkspaceRepo, _) => {
                return self.apply_workspace_repo_card(
                    card.id.strip_prefix("workspace_repo:")?,
                    WorkspaceRepoCardAction::Dismiss,
                );
            }
            (DeckCardKind::Terminal, _) => {
                return self.apply_terminal_card(
                    card.id.strip_prefix("terminal_card:")?,
                    TerminalCardAction::Dismiss,
                );
            }
            (DeckCardKind::VaultSecret, _) => {
                return self.apply_vault_card(
                    card.id.strip_prefix("vault_card:")?,
                    VaultCardAction::Dismiss,
                );
            }
            (DeckCardKind::Chat, _) => {
                self.close_chat_card();
                self.keep_viewed_card();
                self.sync_task_to_selected_deck();
                return None;
            }
            (DeckCardKind::Reply, _) => {
                self.dismiss_reply_card(card.id.strip_prefix("reply:")?);
                self.keep_viewed_card();
                self.sync_task_to_selected_deck();
                return None;
            }
            // why: closing results drops work, so the card asks first.
            (DeckCardKind::Results, Some(decision_id)) => {
                if !viewed {
                    self.apply_action_inner(UiAction::SelectDeckIndex(index));
                }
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
        if viewed {
            self.plan_step = 0;
            self.close_card_menus();
        }
        self.keep_viewed_card();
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
