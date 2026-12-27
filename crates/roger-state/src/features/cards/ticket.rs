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
        let external = self.features.settings.external.as_ref();
        if external.is_some_and(|status| !status.linear.configured) {
            return;
        }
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
            let artifact_version = self
                .decision_by_id(decision_id)
                .and_then(|decision| self.plan_artifact(decision_id, &decision.task_id))
                .map(|artifact| artifact.version.max(0) as usize)
                .unwrap_or(1);
            let view_version = self
                .features
                .cards
                .plan_view
                .as_ref()
                .map(|view| view.version)
                .unwrap_or(1);
            artifact_version.max(view_version) < 2
        })
    }

    pub(crate) fn toggle_ticket_context(&mut self, decision_id: &str) {
        let open = !self.ticket_context_open(decision_id);
        let chosen = &mut self.features.cards.ticket_open;
        chosen.insert(decision_id.to_string(), open);
    }
}

#[cfg(test)]
mod tests {
    use crate::client::ApiError;
    use crate::AppState;
    use roger_protocol::{ApiCommand, LinearCommand, OrchTask};

    #[test]
    fn a_plan_says_nothing_when_its_issue_cannot_be_read() {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.tasks = vec![OrchTask {
            id: "t-1".into(),
            work_key: Some("TILL-12".into()),
            ..Default::default()
        }];
        state.load_ticket_context("t-1");
        let read = ApiCommand::Linear(LinearCommand::Issue {
            id: "TILL-12".into(),
        });
        state.apply_failure(&read, &ApiError::local("Linear API key is not configured"));
        assert_eq!(state.status_toast, None);
    }
}
