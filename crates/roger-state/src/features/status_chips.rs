use crate::logic::integrations::linear_issue_links::issue_url;
use crate::logic::integrations::linear_mentions::linear_context_item;
use crate::logic::integrations::linear_relations::{
    extract_linear_blocking_relations, BlockingRelations,
};
use crate::logic::threads::assignments::assigned_issue_key;
use crate::logic::threads::status_ref_text::{is_status_ref, is_thread_ref};
use crate::logic::threads::thread_context::{build_thread_context_item, ThreadContextOptions};
use crate::logic::threads::thread_status::describe_thread_status;
use crate::logic::threads::ticket_status::{
    linear_ticket_status, ticket_status_label, TicketStatus,
};
use crate::AppState;
use roger_protocol::{AttachedContextItem, StatusRefFound, StatusRefItem, StatusRefTone};
use std::collections::BTreeSet;

const LINK: &str = "](status:";

#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceChip {
    pub name: String,
    pub status: Option<String>,
    pub original: Option<String>,
    pub tone: StatusRefTone,
    pub ticket: Option<TicketStatus>,
    pub gone: bool,
}

pub fn reference_segments(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut segments = Vec::new();
    let mut rest = text;
    let mut from = 0;
    while let Some(middle) = rest[from..].find(LINK).map(|at| from + at) {
        let after = &rest[middle + LINK.len()..];
        let link = rest[..middle]
            .rfind('[')
            .zip(after.find(')'))
            .filter(|(_, close)| is_status_ref(after[..*close].trim()));
        let Some((open, close)) = link else {
            from = middle + LINK.len();
            continue;
        };
        if open > 0 {
            segments.push((&rest[..open], None));
        }
        segments.push((&rest[open + 1..middle], Some(after[..close].trim())));
        rest = &after[close + 1..];
        from = 0;
    }
    if !rest.is_empty() {
        segments.push((rest, None));
    }
    segments
}

fn mentioned(text: &str) -> impl Iterator<Item = &str> {
    reference_segments(text)
        .into_iter()
        .filter_map(|(_, reference)| reference)
}

impl AppState {
    pub fn reference_chip(&self, reference: &str, written: &str) -> ReferenceChip {
        let chip =
            |name: &str, status: Option<String>, original: Option<String>, tone, ticket, gone| {
                ReferenceChip {
                    name: name.to_string(),
                    status,
                    original,
                    tone,
                    ticket,
                    gone,
                }
            };
        let is_thread = is_thread_ref(reference);
        if let Some(task) = self.task_by_id(reference).filter(|_| is_thread) {
            let status = describe_thread_status(task);
            let label = Some(status.label.to_string());
            return chip(&task.title, label, None, status.tone, None, false);
        }
        let answer = self
            .status_of(reference)
            .filter(|answer| answer.found != StatusRefFound::Unavailable);
        let Some(answer) = answer else {
            return chip(written, None, None, StatusRefTone::Muted, None, false);
        };
        let gone = answer.found != StatusRefFound::Live;
        if !is_thread && !gone {
            let kind = answer.issue.as_ref().and_then(|i| i.status_type.as_deref());
            let ticket = linear_ticket_status(kind, &answer.label);
            let status = ticket_status_label(ticket, &answer.label).to_string();
            let original = crate::logic::threads::ticket_status::original_status_name(
                ticket,
                &answer.label,
            )
            .map(str::to_string);
            return chip(
                written,
                Some(status),
                original,
                StatusRefTone::Muted,
                ticket,
                false,
            );
        }
        let name = answer
            .title
            .as_deref()
            .filter(|_| is_thread)
            .unwrap_or(written);
        chip(
            name,
            Some(answer.label.clone()),
            None,
            answer.tone,
            None,
            gone,
        )
    }

    pub fn reference_preview(&self, reference: &str) -> Option<AttachedContextItem> {
        if is_thread_ref(reference) {
            let task = self.task_by_id(reference)?;
            let options = ThreadContextOptions::default();
            return Some(build_thread_context_item(task, &options));
        }
        let answered = self
            .status_of(reference)
            .and_then(|answer| answer.issue.clone());
        answered
            .or_else(|| self.linear_issue(reference))
            .map(|issue| linear_context_item(&issue))
    }

    pub fn reference_url(&self, reference: &str) -> Option<String> {
        let answer: Option<&StatusRefItem> = self.status_of(reference);
        if answer.is_some_and(|answer| answer.found == StatusRefFound::Discarded) {
            return None;
        }
        answer
            .and_then(|answer| answer.issue.as_ref())
            .map(|issue| issue.url.clone())
            .filter(|url| !url.is_empty())
            .or_else(|| issue_url(reference, self.features.linear.workspace.as_ref()))
    }

    pub fn linear_relations(&self, issue_key: &str) -> BlockingRelations<'_> {
        let key = issue_key.trim().to_uppercase();
        let answered = self
            .status_of(&key)
            .and_then(|answer| answer.issue.as_ref())
            .map(|issue| issue.relations.as_slice());
        let relations = answered.or_else(|| {
            self.linear_issues
                .iter()
                .find(|issue| issue.identifier.trim().eq_ignore_ascii_case(&key))
                .map(|issue| issue.relations.as_slice())
        });
        extract_linear_blocking_relations(issue_key, relations.unwrap_or_default())
    }

    fn shown_references(&self) -> BTreeSet<String> {
        let mut shown = BTreeSet::new();
        let cards = self.deck_cards();
        let card = cards.get(self.selected_deck_index.min(cards.len().saturating_sub(1)));
        let ids = [
            card.map(|card| card.task_id.as_str()),
            self.inspector_task_id.as_deref(),
        ];
        for task in ids
            .into_iter()
            .flatten()
            .filter_map(|id| self.task_by_id(id))
        {
            if let Some(key) = assigned_issue_key(task) {
                let key = key.to_uppercase();
                let relations = self.linear_relations(&key);
                let related = relations.blocked_by.iter().chain(&relations.blocks);
                shown.extend(related.map(|issue| issue.identifier.to_string()));
                shown.insert(key);
            }
            let threads = self.tasks.iter().filter(|sub| {
                sub.id == task.id || sub.parent_task_id.as_deref() == Some(task.id.as_str())
            });
            let mut texts: Vec<&str> = threads.map(|sub| sub.latest_summary.as_str()).collect();
            for action in &task.suggested_actions {
                texts.push(&action.label);
                texts.extend(action.description.as_deref());
            }
            for decision in self.decisions.iter().filter(|d| d.task_id == task.id) {
                texts.extend([decision.summary.as_str(), decision.question.as_str()]);
                texts.extend(decision.questions.iter().map(|q| q.prompt.as_str()));
                let asked = decision.questions.iter().flat_map(|q| &q.options);
                for option in decision.options.iter().chain(asked) {
                    texts.push(&option.label);
                    texts.extend(option.description.as_deref());
                }
            }
            shown.extend(texts.into_iter().flat_map(mentioned).map(str::to_string));
            for message in self.task_messages.get(&task.id).into_iter().flatten() {
                shown.extend(mentioned(&message.content).map(str::to_string));
            }
        }
        for message in &self.features.chats.messages {
            shown.extend(mentioned(&message.content).map(str::to_string));
        }
        shown
    }

    pub(crate) fn watch_shown_references(&mut self) {
        let (threads, issues): (BTreeSet<String>, BTreeSet<String>) = self
            .shown_references()
            .into_iter()
            .partition(|reference| is_thread_ref(reference));
        let unknown: Vec<String> = threads
            .into_iter()
            .filter(|id| self.task_by_id(id).is_none())
            .collect();
        let now = self.now_ms;
        let linear = &mut self.features.linear;
        for id in unknown {
            linear.statuses.lookup_thread(&id, now);
        }
        for gone in linear.shown.difference(&issues) {
            linear.statuses.unwatch(gone);
        }
        for key in issues.difference(&linear.shown) {
            linear.statuses.watch(key, now);
        }
        linear.shown = issues;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_protocol::{ChatMessage, LinearCommand, OrchTask};

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state
    }

    #[test]
    fn status_links_are_split_from_the_text_around_them() {
        assert_eq!(
            reference_segments("After [Till fix](status:otask_1) and [ENG-2](status:ENG-2)."),
            vec![
                ("After ", None),
                ("Till fix", Some("otask_1")),
                (" and ", None),
                ("ENG-2", Some("ENG-2")),
                (".", None),
            ]
        );
        let broken = "see ](status:ENG-2) [x](status:no)";
        assert_eq!(reference_segments(broken), vec![(broken, None)]);
    }

    #[test]
    fn a_chip_names_a_known_thread_with_its_status_and_keeps_the_written_name_otherwise() {
        let mut state = live();
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            title: "Round till totals".into(),
            ..Default::default()
        }];
        let known = state.reference_chip("otask_1", "the rounding");
        assert_eq!(known.name, "Round till totals");
        assert!(known.status.is_some());
        let unknown = state.reference_chip("ENG-2", "ENG-2");
        assert_eq!((unknown.name.as_str(), unknown.status), ("ENG-2", None));
    }

    #[test]
    fn what_a_chat_mentions_is_looked_up() {
        let mut state = live();
        state.features.chats.messages = vec![ChatMessage {
            content: "Waits on [ENG-2](status:ENG-2) and [that](status:otask_9)".into(),
            ..Default::default()
        }];
        state.tick(1_000);
        state.tick(2_000);
        let asked = state.take_effects().into_iter().any(|effect| {
            let wanted = LinearCommand::StatusRefs {
                refs: vec!["otask_9".into(), "ENG-2".into()],
            };
            format!("{effect:?}").contains(&format!("{wanted:?}"))
        });
        assert!(asked);
    }
}
