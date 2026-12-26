use super::toggle;
use crate::client::ApiError;
use crate::logic::integrations::slack_threads::{
    append_slack_note, format_slack_transcript, max_slack_ts, merge_slack_thread, pick_slack_poll,
    slack_messages_to_add, slack_poll_delay, thread_name, SLACK_BACKGROUND_GAP_MS,
    SLACK_BACKGROUND_POLL_MS, SLACK_OPEN_POLL_MS,
};
use crate::{AppState, BackendEffect};
use roger_core::{SlackAction, SlackAddTarget};
use roger_protocol::{
    CreatePlanRepliesBody, PlanCommand, SendTaskMessageBody, SlackChannel, SlackCommand,
    SlackReplyResponse, SlackThread, SlackThreadMessage, TaskCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PollHealth {
    due_at: i64,
    failures: u32,
}

/// Messages on their way from Slack into a thread or a plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Delivery {
    slack_id: String,
    newest_ts: String,
    request_key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SlackState {
    pub open: Option<String>,
    /// Where the unread messages started when the open conversation came on screen.
    pub divider_ts: Option<String>,
    pub conversations: HashMap<String, Vec<SlackThreadMessage>>,
    pub drafts: HashMap<String, String>,
    pub ticked: HashMap<String, Vec<String>>,
    pub errors: HashMap<String, String>,
    pub channels: Vec<SlackChannel>,
    pub list_error: Option<String>,
    deliveries: Vec<Delivery>,
    health: HashMap<String, PollHealth>,
    background_not_before: i64,
    paused_until: i64,
    /// The keys the threads were read with. Other keys may belong to someone else.
    #[serde(skip)]
    keys: Option<(String, String)>,
}

impl AppState {
    pub fn slack_thread(&self, id: &str) -> Option<&SlackThread> {
        self.slack_threads.iter().find(|thread| thread.id == id)
    }

    pub(crate) fn apply_slack(&mut self, action: SlackAction) -> Option<BackendEffect> {
        match action {
            SlackAction::Open(id) => {
                let divider = self.slack_thread(&id)?.last_read_ts.clone();
                self.features.slack.open = Some(id.clone());
                self.features.slack.divider_ts = divider;
                return self.request(SlackCommand::Messages { id });
            }
            SlackAction::Back => self.features.slack.open = None,
            SlackAction::Retry(id) => {
                self.features.slack.paused_until = 0;
                self.features.slack.errors.remove(&id);
                return self.request(SlackCommand::Messages { id });
            }
            SlackAction::Draft { id, text } => {
                self.features.slack.drafts.insert(id, text);
            }
            SlackAction::Send(id) => {
                let text = self.features.slack.drafts.get(&id)?.trim().to_string();
                let command = SlackCommand::Reply {
                    id: id.clone(),
                    text: text.clone(),
                };
                if text.is_empty() || self.is_loading(command.clone()) {
                    return None;
                }
                self.features.slack.errors.remove(&id);
                return self.request(command);
            }
            SlackAction::Watch(url) => {
                return self.request(SlackCommand::Watch {
                    url: url.trim().to_string(),
                });
            }
            SlackAction::StopWatching(id) => return self.request(SlackCommand::Unwatch { id }),
            SlackAction::ToggleTick { id, ts } => {
                toggle(self.features.slack.ticked.entry(id).or_default(), ts);
            }
            SlackAction::Add { id, target } => return self.add_slack_messages(id, target),
            SlackAction::SetPaneCollapsed(collapsed) => {
                self.edit_prefs(|prefs| prefs.slack_pane_collapsed = collapsed);
            }
        }
        None
    }

    fn add_slack_messages(&mut self, id: String, target: SlackAddTarget) -> Option<BackendEffect> {
        if self.block_if_read_only("adding Slack messages") {
            return None;
        }
        let slack = &self.features.slack;
        if slack.deliveries.iter().any(|known| known.slack_id == id) {
            return None;
        }
        let thread = self.slack_thread(&id)?;
        let ticked: Vec<&str> = slack
            .ticked
            .get(&id)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let messages: Vec<SlackThreadMessage> = slack_messages_to_add(
            slack.conversations.get(&id)?,
            thread.last_added_ts.as_deref(),
            &ticked,
        )
        .into_iter()
        .cloned()
        .collect();
        let newest_ts = messages.last()?.message.ts.clone();
        let content = format_slack_transcript(thread, &messages, self.utc_offset_minutes);
        let title = format!(
            "From Slack: {}",
            thread_name(&thread.channel_label, thread.channel_kind)
        );
        let effect = match target {
            SlackAddTarget::PlanReply { decision_id } => self.request(PlanCommand::CreateReplies {
                decision_id,
                body: CreatePlanRepliesBody {
                    content,
                    title: Some(title),
                    ..Default::default()
                },
            }),
            SlackAddTarget::Followup { task_id } => self.request(TaskCommand::Send {
                task_id,
                body: SendTaskMessageBody {
                    content,
                    ..Default::default()
                },
            }),
            SlackAddTarget::DecisionNote { decision_id } => {
                let draft = self.draft_mut(&decision_id);
                draft.note = append_slack_note(&draft.note, &content);
                return self.slack_messages_added(&id, &newest_ts);
            }
            SlackAddTarget::QuestionNote {
                decision_id,
                question_id,
            } => {
                let answer = self.answer_mut(&decision_id, question_id);
                let text = if answer.is_custom() {
                    &mut answer.custom_text
                } else {
                    &mut answer.note
                };
                *text = append_slack_note(text, &content);
                return self.slack_messages_added(&id, &newest_ts);
            }
        };
        if let Some(BackendEffect::Api(command)) = &effect {
            self.features.slack.deliveries.push(Delivery {
                slack_id: id,
                newest_ts,
                request_key: command.key(),
            });
        }
        effect
    }

    /// Marks messages as added here first, so a failed save cannot offer them again.
    fn slack_messages_added(&mut self, id: &str, newest_ts: &str) -> Option<BackendEffect> {
        self.features.slack.ticked.remove(id);
        let thread = self.slack_threads.iter_mut().find(|t| t.id == id)?;
        let newest = max_slack_ts(thread.last_added_ts.as_deref(), Some(newest_ts));
        thread.last_added_ts = newest.map(str::to_string);
        self.request(SlackCommand::MarkAdded {
            id: id.to_string(),
            ts: newest_ts.to_string(),
        })
    }

    /// Follows up on a request that carried Slack messages.
    pub(crate) fn settle_slack_delivery(&mut self, request_key: &str, error: Option<&str>) {
        let deliveries = &mut self.features.slack.deliveries;
        let Some(index) = deliveries.iter().position(|d| d.request_key == request_key) else {
            return;
        };
        let delivery = deliveries.remove(index);
        if let Some(error) = error {
            let errors = &mut self.features.slack.errors;
            errors.insert(delivery.slack_id, error.to_string());
            return;
        }
        let effect = self.slack_messages_added(&delivery.slack_id, &delivery.newest_ts);
        self.pending_effects.extend(effect);
    }

    // --- What Slack says ---

    pub(crate) fn receive_slack_thread(&mut self, thread: SlackThread) {
        match self.slack_threads.iter_mut().find(|t| t.id == thread.id) {
            Some(known) => *known = merge_slack_thread(known, &thread),
            None => self.slack_threads.insert(0, thread),
        }
    }

    /// Threads the user stopped watching leave with their messages and drafts. The open one
    /// stays until its own read says it is gone.
    pub(crate) fn receive_slack_threads(&mut self, threads: Vec<SlackThread>) {
        let open = self.features.slack.open.clone();
        let gone: Vec<String> = self
            .slack_threads
            .iter()
            .map(|thread| thread.id.clone())
            .filter(|id| threads.iter().all(|t| t.id != *id) && open.as_ref() != Some(id))
            .collect();
        for id in gone {
            self.forget_slack_thread(&id);
        }
        let mut known = std::mem::take(&mut self.slack_threads);
        for thread in threads {
            match known.iter().position(|k| k.id == thread.id) {
                Some(index) => {
                    let merged = merge_slack_thread(&known.remove(index), &thread);
                    self.slack_threads.push(merged);
                }
                None => self.slack_threads.push(thread),
            }
        }
        self.slack_threads.append(&mut known);
        self.features.slack.list_error = None;
    }

    pub(crate) fn receive_slack_messages(
        &mut self,
        id: &str,
        thread: SlackThread,
        messages: Vec<SlackThreadMessage>,
    ) {
        self.receive_slack_thread(thread);
        let newest = messages.last().map(|message| message.message.ts.clone());
        let slack = &mut self.features.slack;
        slack.conversations.insert(id.to_string(), messages);
        slack.errors.remove(id);
        let on_screen = slack.open.as_deref() == Some(id) && self.slack_panel_open;
        self.schedule_slack(id, 0, 0);
        let unread = self.slack_thread(id).is_some_and(|t| t.unread_count > 0);
        if let (Some(ts), true, false) = (newest, unread && on_screen, self.read_only) {
            self.enqueue(SlackCommand::MarkRead {
                id: id.to_string(),
                ts,
            });
        }
    }

    pub(crate) fn slack_refreshed(&mut self, id: &str, thread: SlackThread) {
        self.receive_slack_thread(thread);
        self.features.slack.errors.remove(id);
        self.schedule_slack(id, 0, 0);
    }

    pub(crate) fn slack_reply_sent(&mut self, id: &str, reply: SlackReplyResponse) {
        let slack = &mut self.features.slack;
        slack.drafts.remove(id);
        if let Some(messages) = slack.conversations.get_mut(id) {
            messages.retain(|known| known.message.ts != reply.message.message.ts);
            messages.push(reply.message);
        }
        self.receive_slack_thread(reply.thread);
    }

    pub(crate) fn forget_slack_thread(&mut self, id: &str) {
        self.slack_threads.retain(|thread| thread.id != id);
        let slack = &mut self.features.slack;
        slack.conversations.remove(id);
        slack.drafts.remove(id);
        slack.ticked.remove(id);
        slack.errors.remove(id);
        slack.health.remove(id);
        if slack.open.as_deref() == Some(id) {
            slack.open = None;
        }
    }

    pub(crate) fn slack_failed(&mut self, id: &str, error: &ApiError) {
        let health = self.features.slack.health.get(id);
        let failures = health.map_or(0, |health| health.failures);
        let retry_after = error.data["retry_after"].as_i64().unwrap_or(0);
        if retry_after > 0 {
            self.features.slack.paused_until = self.now_ms + retry_after * 1_000;
        }
        let errors = &mut self.features.slack.errors;
        errors.insert(id.to_string(), error.message.clone());
        self.schedule_slack(id, failures + 1, retry_after);
    }

    /// Drops everything when the Slack keys change.
    pub(crate) fn check_slack_keys(&mut self, bot_token: &str, user_token: &str) {
        let keys = (bot_token.to_string(), user_token.to_string());
        let known = self.features.slack.keys.as_ref();
        if known.is_some_and(|known| *known != keys) {
            self.slack_threads.clear();
            self.features.slack = SlackState::default();
            self.enqueue(SlackCommand::Threads {});
        }
        self.features.slack.keys = Some(keys);
    }

    // --- Keeping conversations fresh ---

    fn schedule_slack(&mut self, id: &str, failures: u32, retry_after: i64) {
        let is_open = self.features.slack.open.as_deref() == Some(id);
        let base = if is_open {
            SLACK_OPEN_POLL_MS
        } else {
            SLACK_BACKGROUND_POLL_MS
        };
        let due_at = self.now_ms + slack_poll_delay(base, failures, retry_after);
        let health = &mut self.features.slack.health;
        health.insert(id.to_string(), PollHealth { due_at, failures });
    }

    fn slack_due_at(&self, id: &str) -> i64 {
        let health = self.features.slack.health.get(id);
        health.map_or(0, |health| health.due_at)
    }

    pub(crate) fn poll_slack(&mut self) {
        let now = self.now_ms;
        if now < self.features.slack.paused_until || !self.slack_panel_open {
            return;
        }
        let open = self.features.slack.open.clone();
        if let Some(id) = open.clone().filter(|id| self.slack_due_at(id) <= now) {
            self.enqueue(SlackCommand::Messages { id });
        }
        let others = self
            .slack_threads
            .iter()
            .filter(|thread| Some(&thread.id) != open.as_ref())
            .map(|thread| (thread.id.as_str(), self.slack_due_at(&thread.id)));
        let next = pick_slack_poll(others, now, self.features.slack.background_not_before)
            .filter(|poll| poll.delay_ms <= 0)
            .map(|poll| poll.id.to_string());
        if let Some(id) = next {
            self.features.slack.background_not_before = now + SLACK_BACKGROUND_GAP_MS;
            self.enqueue(SlackCommand::Refresh { id });
        }
    }
}
