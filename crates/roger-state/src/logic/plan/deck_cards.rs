use super::text::{is_space, non_empty, trim, trim_start};
use roger_protocol::{McpSetup, OrchDecision, OrchStandaloneChat, OrchTask};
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
}

/// Questions from the sub-threads of one parent, which share a card.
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

/// Ticket prefix by project id. Projects without one use `R`.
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

fn internal_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    if task.ticket_number == 0 {
        return None;
    }
    let prefix = task
        .project_id
        .as_ref()
        .and_then(|id| non_empty(prefixes.get(id).map(String::as_str)))
        .unwrap_or("R");
    Some(format!("{prefix}-{}", task.ticket_number))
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

/// Thread title without the ticket ID that is shown next to it.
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

    /// The step, then the other ticket ID and the sub-thread it came from, where there is one.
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
            _ => DeckCardPopup {
                title: self.title(),
                meta: step,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, title: &str, work_key: Option<&str>, ticket_number: i64) -> OrchTask {
        OrchTask {
            id: id.to_string(),
            title: title.to_string(),
            work_key: work_key.map(str::to_string),
            ticket_number,
            ..OrchTask::default()
        }
    }

    fn tls() -> OrchTask {
        task("t1", "Plan CA-964: Tighten TLS", Some("CA-964"), 158)
    }

    fn decision(kind: &str) -> OrchDecision {
        OrchDecision {
            kind: kind.to_string(),
            ..OrchDecision::default()
        }
    }

    fn chat(title: &str) -> OrchStandaloneChat {
        OrchStandaloneChat {
            title: title.to_string(),
            ..OrchStandaloneChat::default()
        }
    }

    fn item<'a>(kind: DeckItemKind<'a>, task: Option<&'a OrchTask>) -> DeckItem<'a> {
        DeckItem {
            kind,
            task,
            ask: None,
        }
    }

    fn popup(title: &str, meta: &str) -> DeckCardPopup {
        DeckCardPopup {
            title: title.to_string(),
            meta: meta.to_string(),
        }
    }

    #[test]
    fn a_tab_shows_the_ticket_id_with_the_step_and_title_in_its_tooltip() {
        let none = TicketPrefixes::new();
        let task = tls();
        let (plan, choice) = (decision("plan"), decision("decision"));
        for (kind, step, tone) in [
            (DeckItemKind::Decision(&plan), "Plan", DeckCardTone::Plan),
            (
                DeckItemKind::Decision(&choice),
                "Decision",
                DeckCardTone::Warn,
            ),
            (DeckItemKind::Approval, "Approval", DeckCardTone::Danger),
            (DeckItemKind::Permission, "Permission", DeckCardTone::Danger),
            (DeckItemKind::Review, "Review", DeckCardTone::Accent),
            (DeckItemKind::Results, "Results", DeckCardTone::Accent),
            (DeckItemKind::Blocked, "Blocked", DeckCardTone::Muted),
        ] {
            let card = item(kind, Some(&task));
            assert_eq!(card.tab_text(&none), "CA-964");
            assert_eq!(
                card.tooltip(&none),
                format!("CA-964: Tighten TLS — {step} · R-158")
            );
            assert_eq!(card.tone(), tone);
        }
    }

    #[test]
    fn an_internal_id_is_not_repeated_in_the_tooltip() {
        let none = TicketPrefixes::new();
        let task = task("t1", "Tidy", None, 158);
        let review = item(DeckItemKind::Review, Some(&task));
        assert_eq!(review.tab_text(&none), "R-158");
        assert_eq!(review.tooltip(&none), "R-158: Tidy — Review");
    }

    #[test]
    fn cards_without_a_thread_or_an_id_keep_their_step_word() {
        let none = TicketPrefixes::new();
        let setup = McpSetup {
            query: "linear".to_string(),
            ..McpSetup::default()
        };
        let quick = chat("Quick question");
        let old = task("t1", "Tidy", None, 0);
        let choice = decision("decision");
        let chat_kind = |active, tab_count| DeckItemKind::Chat { active, tab_count };
        for (card, text, tooltip, tone) in [
            (
                item(
                    DeckItemKind::Reply {
                        first_prompt: Some("Why?"),
                    },
                    None,
                ),
                "Reply",
                "Why?",
                DeckCardTone::Reply,
            ),
            (
                item(DeckItemKind::McpSetup(&setup), None),
                "MCP setup",
                "MCP setup: linear",
                DeckCardTone::Accent,
            ),
            (
                item(chat_kind(Some(&quick), 1), None),
                "Chat",
                "Quick question",
                DeckCardTone::Accent,
            ),
            (
                item(chat_kind(None, 0), None),
                "Chat",
                "Chat",
                DeckCardTone::Accent,
            ),
            (
                item(DeckItemKind::Review, Some(&old)),
                "Review",
                "Tidy — Review",
                DeckCardTone::Accent,
            ),
            (
                item(DeckItemKind::Decision(&choice), None),
                "Decision",
                "Decision",
                DeckCardTone::Warn,
            ),
        ] {
            assert_eq!(card.tab_text(&none), text);
            assert_eq!(card.tooltip(&none), tooltip);
            assert_eq!(card.tone(), tone);
        }
    }

    #[test]
    fn a_subthread_question_shows_its_parent_and_names_the_subthread() {
        let none = TicketPrefixes::new();
        let parent = task("p", "Compare logins", None, 7);
        let child = task("s1", "B: OAuth", None, 9);
        let choice = decision("decision");
        let card = DeckItem {
            ask: Some(SubthreadAsk {
                parent: &parent,
                task_ids: vec!["s1", "s2"],
            }),
            ..item(DeckItemKind::Decision(&choice), Some(&child))
        };
        assert_eq!(card.thread().unwrap().id, "p");
        assert_eq!(card.tab_text(&none), "R-7");
        assert_eq!(
            card.tooltip(&none),
            "R-7: Compare logins — Decision · from B: OAuth"
        );
        assert_eq!(card.task_ids(), ["s1", "s2"]);
        assert_eq!(
            card.popup(&none),
            popup("Compare logins", "Decision · from B: OAuth")
        );
    }

    #[test]
    fn popups_do_not_repeat_internal_ids() {
        let none = TicketPrefixes::new();
        let plan = decision("plan");
        let (linear, internal) = (tls(), task("t2", "Plan: Detached sandbox", None, 166));
        assert_eq!(
            item(DeckItemKind::Decision(&plan), Some(&linear)).popup(&none),
            popup("Tighten TLS", "Plan · R-158")
        );
        assert_eq!(
            item(DeckItemKind::Decision(&plan), Some(&internal)).popup(&none),
            popup("Plan: Detached sandbox", "Plan")
        );
    }

    #[test]
    fn popups_without_a_thread() {
        let none = TicketPrefixes::new();
        let setup = McpSetup {
            query: "linear".to_string(),
            ..McpSetup::default()
        };
        let (quick, follow_up) = (chat("Quick question"), chat("Follow-up"));
        let chat_popup =
            |active, tab_count| item(DeckItemKind::Chat { active, tab_count }, None).popup(&none);
        assert_eq!(
            item(
                DeckItemKind::Reply {
                    first_prompt: Some("Why?")
                },
                None
            )
            .popup(&none),
            popup("Why?", "Reply")
        );
        assert_eq!(
            item(DeckItemKind::McpSetup(&setup), None).popup(&none),
            popup("linear", "MCP setup")
        );
        assert_eq!(chat_popup(Some(&quick), 1), popup("Quick question", "Chat"));
        assert_eq!(
            chat_popup(Some(&follow_up), 2),
            popup("Follow-up", "Chat · 2 tabs")
        );
        assert_eq!(chat_popup(None, 0), popup("Standalone chat", "Chat"));
    }

    #[test]
    fn project_prefixes_reach_tab_text_tooltip_and_popup() {
        let prefixes = TicketPrefixes::from([("p-aoe".to_string(), "AOES".to_string())]);
        let mut internal = task("t3", "AOES-12: Update charts", None, 12);
        internal.project_id = Some("p-aoe".to_string());
        let review = item(DeckItemKind::Review, Some(&internal));
        assert_eq!(review.tab_text(&prefixes), "AOES-12");
        assert_eq!(review.tooltip(&prefixes), "AOES-12: Update charts — Review");
        assert_eq!(review.popup(&prefixes), popup("Update charts", "Review"));

        let plan = decision("plan");
        let mut linear = tls();
        linear.project_id = Some("p-aoe".to_string());
        let card = item(DeckItemKind::Decision(&plan), Some(&linear));
        assert_eq!(card.tab_text(&prefixes), "CA-964");
        assert_eq!(
            card.tooltip(&prefixes),
            "CA-964: Tighten TLS — Plan · AOES-158"
        );
        assert_eq!(
            card.popup(&prefixes),
            popup("Tighten TLS", "Plan · AOES-158")
        );
    }
}
