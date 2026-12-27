use crate::logic::integrations::linear_issue_links::{issue_url, split_status_refs};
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
use roger_protocol::{
    AttachedContextItem, LinearWorkspace, StatusRefFound, StatusRefItem, StatusRefTone,
};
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

fn fence_marker(line: &str) -> Option<(u8, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.as_bytes().first().copied()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    (count >= 3).then_some((first, count))
}

fn plain_markdown_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut buf = String::new();
    for line in text.lines() {
        if let Some((ch, min_len)) = fence {
            let trimmed = line.trim_start();
            let count = trimmed.bytes().take_while(|&b| b == ch).count();
            if count >= min_len && trimmed[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if let Some((ch, len)) = fence_marker(line) {
            if ch != b'`' || !line.trim_start()[len..].contains('`') {
                if !buf.is_empty() {
                    chunks.push(std::mem::take(&mut buf));
                }
                fence = Some((ch, len));
                continue;
            }
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                let after = i + ticks;
                if let Some(close_rel) = find_closing_ticks(&line[after..], ticks) {
                    if !buf.is_empty() {
                        chunks.push(std::mem::take(&mut buf));
                    }
                    i = after + close_rel + ticks;
                    continue;
                }
                buf.push_str(&line[i..after]);
                i = after;
                continue;
            }
            if bytes[i] == b'[' {
                if let Some(skip_len) = external_md_link_len(&line[i..]) {
                    if !buf.is_empty() {
                        chunks.push(std::mem::take(&mut buf));
                    }
                    i += skip_len;
                    continue;
                }
            }
            let ch = line[i..].chars().next().unwrap();
            buf.push(ch);
            i += ch.len_utf8();
        }
        buf.push('\n');
    }
    if !buf.is_empty() {
        chunks.push(buf);
    }
    chunks
}

fn find_closing_ticks(text: &str, ticks: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let count = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if count == ticks {
                return Some(i);
            }
            i += count;
        } else {
            i += 1;
        }
    }
    None
}

fn external_md_link_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('[')?;
    let close_bracket = body.find(']')?;
    let after = body[close_bracket..].strip_prefix("](")?;
    let close_paren = after.find(')')?;
    let dest = after[..close_paren].trim();
    if dest.starts_with("status:") || dest.starts_with("artifact:") {
        return None;
    }
    Some(1 + close_bracket + 2 + close_paren + 1)
}

fn collect_mentioned(
    text: &str,
    workspace: Option<&LinearWorkspace>,
    out: &mut BTreeSet<String>,
) {
    if text.is_empty() {
        return;
    }
    for chunk in plain_markdown_chunks(text) {
        for segment in split_status_refs(&chunk, workspace) {
            if let Some(reference) = segment.status_ref {
                out.insert(reference);
            }
        }
    }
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
        let workspace = self.features.linear.workspace.as_ref();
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
            texts.push(&task.goal);
            texts.extend(task.block_note.as_deref());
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
                if let Some(artifact) = self.plan_artifact(&decision.id, &task.id) {
                    texts.extend(self.artifact_text(&artifact.id));
                }
                for message in self.decision_chats.get(&decision.id).into_iter().flatten() {
                    texts.push(&message.content);
                }
                for side_chat in self
                    .features
                    .chats
                    .plan_side_chats
                    .iter()
                    .filter(|chat| chat.decision_id == decision.id)
                {
                    texts.extend(side_chat.messages.iter().map(|m| m.content.as_str()));
                }
                for reply in self
                    .features
                    .cards
                    .plan_replies
                    .iter()
                    .filter(|reply| reply.decision_id == decision.id)
                {
                    texts.extend(reply.messages.iter().map(|m| m.content.as_str()));
                }
            }
            for text in texts {
                collect_mentioned(text, workspace, &mut shown);
            }
            for message in self.task_messages.get(&task.id).into_iter().flatten() {
                collect_mentioned(&message.content, workspace, &mut shown);
            }
        }
        if let Some(view) = &self.features.cards.plan_view {
            collect_mentioned(view.text(), workspace, &mut shown);
            for section in &view.sections {
                collect_mentioned(&section.body, workspace, &mut shown);
                if let Some(prev) = section.previous_body.as_deref() {
                    collect_mentioned(prev, workspace, &mut shown);
                }
            }
        }
        if let Some(card) = card.filter(|c| c.kind == crate::DeckCardKind::Reply) {
            if let Some(reply) = self
                .features
                .cards
                .reply_cards
                .iter()
                .find(|r| r.id == card.id)
            {
                for turn in &reply.turns {
                    collect_mentioned(&turn.prompt_text, workspace, &mut shown);
                    collect_mentioned(&turn.reply_content, workspace, &mut shown);
                }
            }
        }
        if let Some(artifact_id) = self.features.artifacts.open.as_deref() {
            if let Some(text) = self.artifact_text(artifact_id) {
                collect_mentioned(text, workspace, &mut shown);
            }
        }
        if let Some(file) = self.features.files.content.as_ref() {
            if let Some(text) = file.content.as_deref() {
                collect_mentioned(text, workspace, &mut shown);
            }
        }
        for message in &self.features.chats.messages {
            collect_mentioned(&message.content, workspace, &mut shown);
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

    #[test]
    fn bare_issue_keys_are_batched_once_and_code_or_unknown_teams_are_ignored() {
        let mut state = live();
        state.features.linear.workspace = Some(LinearWorkspace {
            url_key: "acme".into(),
            team_keys: vec!["ENG".into(), "DES".into()],
        });
        state.features.chats.messages = vec![ChatMessage {
            content: "Unblocks ENG-102 and DES-301, not UTF-8, `ENG-999`, [ENG-888](https://example.com), or:\n```\nENG-777\n```".into(),
            ..Default::default()
        }];
        state.tick(1_000);
        let status_refs = |state: &mut AppState| -> Vec<Vec<String>> {
            state
                .take_effects()
                .into_iter()
                .filter_map(|effect| match effect {
                    crate::BackendEffect::Api(cmd) => match *cmd {
                        roger_protocol::ApiCommand::Linear(LinearCommand::StatusRefs { refs }) => {
                            Some(refs)
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            status_refs(&mut state),
            vec![vec!["DES-301".to_string(), "ENG-102".to_string()]]
        );
        state.tick(2_000);
        assert!(status_refs(&mut state).is_empty());
    }

    #[test]
    fn more_than_fifty_bare_issue_keys_are_split_into_batches_of_fifty() {
        let mut state = live();
        state.features.linear.workspace = Some(LinearWorkspace {
            url_key: "acme".into(),
            team_keys: vec!["ENG".into()],
        });
        let content = (1..=65)
            .map(|n| format!("ENG-{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        state.features.chats.messages = vec![ChatMessage {
            content,
            ..Default::default()
        }];
        state.tick(1_000);
        let sizes: Vec<usize> = state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                crate::BackendEffect::Api(cmd) => match *cmd {
                    roger_protocol::ApiCommand::Linear(LinearCommand::StatusRefs { refs }) => {
                        Some(refs.len())
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(sizes, vec![50, 15]);
    }
}
