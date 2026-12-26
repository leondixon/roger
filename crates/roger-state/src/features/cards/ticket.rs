use crate::logic::threads::assignments::assigned_issue_key;
use crate::AppState;
use roger_protocol::LinearCommand;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TicketContext<'a> {
    pub title: &'a str,
    pub status: &'a str,
    pub status_type: Option<&'a str>,
    pub url: &'a str,
    pub description: Option<&'a str>,
}

impl AppState {
    pub fn ticket_issue(&self, key: &str) -> Option<TicketContext<'_>> {
        let mut read = self.features.linear.issues.values();
        if let Some(issue) = read.find(|issue| issue.identifier.eq_ignore_ascii_case(key)) {
            return Some(TicketContext {
                title: &issue.title,
                status: &issue.status,
                status_type: issue.status_type.as_deref(),
                url: &issue.url,
                description: Some(issue.description.trim()),
            });
        }
        let mut assigned = self.linear_issues.iter();
        let issue = assigned.find(|issue| issue.identifier.eq_ignore_ascii_case(key))?;
        Some(TicketContext {
            title: &issue.title,
            status: &issue.state.name,
            status_type: Some(&issue.state.state_type),
            url: &issue.url,
            description: None,
        })
    }

    pub(crate) fn load_ticket_context(&mut self, task_id: &str) {
        let Some(key) = self.task_by_id(task_id).and_then(assigned_issue_key) else {
            return;
        };
        let key = key.to_string();
        let mut read = self.features.linear.issues.values();
        let known = read.any(|issue| issue.identifier.eq_ignore_ascii_case(&key));
        if !known && self.features.cards.read_tickets.insert(key.clone()) {
            self.enqueue(LinearCommand::Issue { id: key });
        }
    }

    pub fn ticket_context_open(&self, decision_id: &str) -> bool {
        let chosen = self.features.cards.ticket_open.get(decision_id);
        chosen.copied().unwrap_or_else(|| {
            let view = self.features.cards.plan_view.as_ref();
            view.is_none_or(|view| view.version < 2)
        })
    }

    pub(crate) fn toggle_ticket_context(&mut self, decision_id: &str) {
        let open = !self.ticket_context_open(decision_id);
        let chosen = &mut self.features.cards.ticket_open;
        chosen.insert(decision_id.to_string(), open);
    }
}
