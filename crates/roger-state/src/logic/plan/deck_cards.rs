use super::text::{is_space, non_empty, trim, trim_start};
use crate::logic::threads::assignments::internal_ticket_id;
use roger_protocol::{
    McpSetup, OrchDecision, OrchStandaloneChat, OrchTask, TerminalCard, WorkerPairCard,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckCardTone {
    Reply,
    Plan,
    Warn,
    Danger,
    Accent,
    Muted,
}

#[derive(Debug, Clone, Copy)]
pub enum DeckItemKind<'a> {
    Chat {
        active: Option<&'a OrchStandaloneChat>,
        tab_count: usize,
    },
    Reply {
        first_prompt: Option<&'a str>,
    },
    Results,
    Decision(&'a OrchDecision),
    Permission,
    Approval,
    Review,
    Blocked,
    McpSetup(&'a McpSetup),
    WorkerPair(&'a WorkerPairCard),
    Terminal(&'a TerminalCard),
}

#[derive(Debug, Clone)]
pub struct SubthreadAsk<'a> {
    pub parent: &'a OrchTask,
    pub task_ids: Vec<&'a str>,
}

#[derive(Debug, Clone)]
pub struct DeckItem<'a> {
    pub kind: DeckItemKind<'a>,
    pub task: Option<&'a OrchTask>,
    pub ask: Option<SubthreadAsk<'a>>,
}

pub type TicketPrefixes = HashMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckCardPopup {
    pub title: String,
    pub meta: String,
}

fn mcp_setup_name(setup: &McpSetup) -> &str {
    let selected = || {
        let id = setup.selected.as_deref()?;
        setup.candidates.iter().find(|c| c.id == id)
    };
    non_empty(setup.server.as_ref().map(|server| server.name.as_str()))
        .or_else(|| non_empty(Some(trim(&setup.query))))
        .or_else(|| non_empty(selected().map(|c| c.name.as_str())))
        .unwrap_or("MCP server")
}

fn issue_key(task: &OrchTask) -> Option<&str> {
    non_empty(task.work_key.as_deref()).filter(|key| !key.contains('/'))
}

fn ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    issue_key(task)
        .map(str::to_string)
        .or_else(|| internal_ticket_id(task, prefixes))
}

fn secondary_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    issue_key(task).and_then(|_| internal_ticket_id(task, prefixes))
}

fn strip_ticket_id<'a>(title: &'a str, id: &str) -> Option<&'a str> {
    let after_plan = title
        .strip_prefix("Plan")
        .filter(|rest| rest.starts_with(is_space))
        .map(trim_start);
    let rest = after_plan
        .and_then(|rest| rest.strip_prefix(id))
        .or_else(|| title.strip_prefix(id))?;
    trim_start(rest)
        .strip_prefix([':', '-', '–', '—'])
        .or_else(|| rest.starts_with(is_space).then_some(rest))
        .map(trim)
        .filter(|title| !title.is_empty())
}

fn display_title<'a>(task: &'a OrchTask, id: Option<&str>) -> &'a str {
    id.and_then(|id| strip_ticket_id(&task.title, id))
        .unwrap_or(&task.title)
}

impl<'a> DeckItem<'a> {
    pub fn label(&self) -> &'static str {
        match self.kind {
            DeckItemKind::Chat { .. } => "Chat",
            DeckItemKind::Reply { .. } => "Reply",
            DeckItemKind::Results => "Results",
            DeckItemKind::Decision(decision) if decision.kind == "plan" => "Plan",
            DeckItemKind::Decision(_) => "Decision",
            DeckItemKind::Permission => "Permission",
            DeckItemKind::Approval => "Approval",
            DeckItemKind::Review => "Review",
            DeckItemKind::Blocked => "Blocked",
            DeckItemKind::McpSetup(_) => "MCP setup",
            DeckItemKind::WorkerPair(_) => "Pair worker",
            DeckItemKind::Terminal(_) => "Terminal",
        }
    }

    pub fn title(&self) -> String {
        match self.kind {
            DeckItemKind::Chat { active, .. } => {
                non_empty(active.map(|chat| chat.title.as_str())).unwrap_or("Chat")
            }
            DeckItemKind::Reply { first_prompt } => {
                non_empty(first_prompt).unwrap_or("Roger Reply")
            }
            DeckItemKind::McpSetup(setup) => {
                return format!("MCP setup: {}", mcp_setup_name(setup));
            }
            DeckItemKind::WorkerPair(card) => {
                let name = non_empty(Some(trim(&card.name))).unwrap_or("worker");
                return format!("Pair worker: {name}");
            }
            DeckItemKind::Terminal(card) => {
                let name = non_empty(Some(trim(&card.machine_name))).unwrap_or("local");
                return format!("Terminal: {name}");
            }
            _ => self.task.map_or(self.label(), |task| task.title.as_str()),
        }
        .to_string()
    }

    pub fn tone(&self) -> DeckCardTone {
        match self.kind {
            DeckItemKind::Reply { .. } => DeckCardTone::Reply,
            DeckItemKind::Decision(decision) if decision.kind == "plan" => DeckCardTone::Plan,
            DeckItemKind::Decision(_) => DeckCardTone::Warn,
            DeckItemKind::Approval | DeckItemKind::Permission => DeckCardTone::Danger,
            DeckItemKind::Review
            | DeckItemKind::Results
            | DeckItemKind::McpSetup(_)
            | DeckItemKind::WorkerPair(_)
            | DeckItemKind::Terminal(_)
            | DeckItemKind::Chat { .. } => DeckCardTone::Accent,
            DeckItemKind::Blocked => DeckCardTone::Muted,
        }
    }

    pub fn task_ids(&self) -> Vec<&'a str> {
        match &self.ask {
            Some(ask) => ask.task_ids.clone(),
            None => self.task.iter().map(|task| task.id.as_str()).collect(),
        }
    }

    pub fn thread(&self) -> Option<&'a OrchTask> {
        self.ask.as_ref().map(|ask| ask.parent).or(self.task)
    }

    pub fn tab_text(&self, prefixes: &TicketPrefixes) -> String {
        self.thread()
            .and_then(|thread| ticket_id(thread, prefixes))
            .unwrap_or_else(|| self.label().to_string())
    }

    fn meta(&self, step: String, thread: &OrchTask, prefixes: &TicketPrefixes) -> String {
        let subthread = self
            .ask
            .as_ref()
            .and_then(|_| non_empty(self.task.map(|task| task.title.as_str())))
            .map(|title| format!("from {title}"));
        [Some(step), secondary_ticket_id(thread, prefixes), subthread]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn tooltip(&self, prefixes: &TicketPrefixes) -> String {
        let Some(thread) = self.thread() else {
            return self.title();
        };
        let id = ticket_id(thread, prefixes);
        let title = display_title(thread, id.as_deref());
        let step = match id {
            Some(id) => format!("{id}: {title} — {}", self.label()),
            None => format!("{title} — {}", self.label()),
        };
        self.meta(step, thread, prefixes)
    }

    pub fn popup(&self, prefixes: &TicketPrefixes) -> DeckCardPopup {
        let step = self.label().to_string();
        if let Some(thread) = self.thread() {
            let id = ticket_id(thread, prefixes);
            return DeckCardPopup {
                title: display_title(thread, id.as_deref()).to_string(),
                meta: self.meta(step, thread, prefixes),
            };
        }
        match self.kind {
            DeckItemKind::Chat { active, tab_count } => DeckCardPopup {
                title: non_empty(active.map(|chat| chat.title.as_str()))
                    .unwrap_or("Standalone chat")
                    .to_string(),
                meta: if tab_count > 1 {
                    format!("Chat · {tab_count} tabs")
                } else {
                    step
                },
            },
            DeckItemKind::McpSetup(setup) => DeckCardPopup {
                title: mcp_setup_name(setup).to_string(),
                meta: step,
            },
            DeckItemKind::WorkerPair(card) => DeckCardPopup {
                title: non_empty(Some(trim(&card.name)))
                    .unwrap_or("Pair worker")
                    .to_string(),
                meta: step,
            },
            DeckItemKind::Terminal(card) => DeckCardPopup {
                title: non_empty(Some(trim(&card.machine_name)))
                    .unwrap_or("Terminal")
                    .to_string(),
                meta: step,
            },
            _ => DeckCardPopup {
                title: self.title(),
                meta: step,
            },
        }
    }
}
