use super::toggle;
use crate::client::ApiError;
use crate::logic::threads::threads_hud::compute_slack_panel_layout;
use crate::logic::integrations::slack_threads::{
    append_slack_note, decide_slack_add_target, format_slack_transcript, max_slack_ts,
    merge_slack_thread, pick_slack_poll, slack_author_name, slack_messages_to_add, slack_poll_delay,
    thread_name,
    ShownQuestion, SlackAddContext, SlackAddTarget as Target, SLACK_BACKGROUND_GAP_MS,
    SLACK_BACKGROUND_POLL_MS, SLACK_OPEN_POLL_MS,
};
use crate::{AppState, BackendEffect, PlanStage};
use roger_core::{SlackAction, SlackAddTarget};
use roger_protocol::{
    CreatePlanRepliesBody, OrchDecision, PlanCommand, SendTaskMessageBody, SettingsCommand,
    SlackChannel, SlackCommand, SlackReplyResponse, SlackThread, SlackThreadMessage, TaskCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const SLACK_WATCH_FIELD: &str = "slack-watch";
const TITLEBAR: f32 = 44.0;

#[derive(Debug, Clone, PartialEq)]
pub struct SlackOffer {
    pub label: String,
    pub reason: Option<&'static str>,
    pub add: Option<(SlackAddTarget, String)>,
}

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
    done: String,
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
    /// why: a failed read, send and add are shown in three different places.
    pub errors: HashMap<String, String>,
    pub send_errors: HashMap<String, String>,
    pub add_errors: HashMap<String, String>,
    pub added: HashMap<String, String>,
    pub loaded: bool,
    pub watch_open: bool,
    /// The window has room for the panel beside the launcher.
    #[serde(skip)]
    pub beside: bool,
    /// The last reply that arrived in the open conversation, for screen readers.
    #[serde(skip)]
    pub announcement: String,
    pub watch_error: Option<String>,
    pub stop_error: Option<String>,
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

    pub fn slack_configured(&self) -> bool {
        if let Some(status) = &self.features.settings.external {
            return status.slack.configured;
        }
        self.settings.as_ref().is_some_and(|settings| {
            !settings.slack_bot_token.is_empty() || !settings.slack_user_token.is_empty()
        })
    }

    pub fn slack_needs_settings(&self) -> bool {
        let status = self.features.settings.external.as_ref();
        status.is_some_and(|status| status.slack.error.is_some())
    }

    pub fn is_adding_from_slack(&self, id: &str) -> bool {
        let deliveries = &self.features.slack.deliveries;
        deliveries.iter().any(|delivery| delivery.slack_id == id)
    }

    pub fn slack_add_offer(&self, id: &str) -> Option<SlackOffer> {
        let thread = self.slack_thread(id)?;
        let slack = &self.features.slack;
        let ticked: Vec<&str> = slack
            .ticked
            .get(id)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let messages = slack.conversations.get(id)?;
        if slack_messages_to_add(messages, thread.last_added_ts.as_deref(), &ticked).is_empty() {
            return None;
        }
        let card = self.selected_deck_card();
        let active_decision_id = card.as_ref().and_then(|card| card.decision_id.as_deref());
        let pending: Vec<OrchDecision> = self
            .decisions
            .iter()
            .filter(|decision| decision.status == "pending")
            .cloned()
            .collect();
        let shown_question = |decision: &OrchDecision| {
            let on_screen = Some(decision.id.as_str()) == active_decision_id
                && !self
                    .features
                    .cards
                    .open_plan_reply
                    .contains_key(&decision.id);
            match self.plan_stage(decision) {
                PlanStage::Question { index, question } if on_screen => Some(ShownQuestion {
                    index,
                    id: question.id.clone(),
                }),
                _ => None,
            }
        };
        let target = decide_slack_add_target(&SlackAddContext {
            thread,
            tasks: &self.tasks,
            active_task: card
                .as_ref()
                .and_then(|card| self.task_by_id(&card.task_id)),
            active_decision_id,
            pending_decisions: &pending,
            shown_question: &shown_question,
        });
        let offer = |label, target, done| SlackOffer {
            label,
            reason: None,
            add: Some((target, done)),
        };
        Some(match target {
            Target::PlanReply {
                decision,
                label,
                done,
            } => offer(
                label,
                SlackAddTarget::PlanReply {
                    decision_id: decision.id.clone(),
                },
                done,
            ),
            Target::QuestionNote {
                decision,
                question_id,
                label,
                done,
            } => offer(
                label,
                SlackAddTarget::QuestionNote {
                    decision_id: decision.id.clone(),
                    question_id,
                },
                done,
            ),
            Target::DecisionNote {
                decision,
                label,
                done,
            } => offer(
                label,
                SlackAddTarget::DecisionNote {
                    decision_id: decision.id.clone(),
                },
                done,
            ),
            Target::Followup {
                task_id,
                label,
                done,
            } => offer(
                label,
                SlackAddTarget::Followup {
                    task_id: task_id.to_string(),
                },
                done,
            ),
            Target::Unavailable { label, reason } => SlackOffer {
                label,
                reason: Some(reason),
                add: None,
            },
            Target::None { label } => SlackOffer {
                label: label.to_string(),
                reason: None,
                add: None,
            },
        })
    }

    pub(crate) fn slack_watched(&mut self, thread: SlackThread) {
        let id = thread.id.clone();
        self.receive_slack_thread(thread);
        let divider = self.slack_thread(&id).and_then(|t| t.last_read_ts.clone());
        self.features.shell.fields.remove(SLACK_WATCH_FIELD);
        let slack = &mut self.features.slack;
        slack.watch_open = false;
        slack.divider_ts = divider;
        slack.open = Some(id.clone());
        self.enqueue(SlackCommand::Messages { id });
    }

    pub fn slack_panel_shown(&self, beside: bool) -> bool {
        if beside {
            !self.prefs.slack_pane_collapsed
        } else {
            self.slack_panel_open
        }
    }

    pub fn set_slack_room(&mut self, window_width: f32, window_height: f32) {
        self.features.slack.beside = slack_fits_beside(window_width, window_height);
    }

    fn announce_slack_reply(&mut self, id: &str, messages: &[SlackThreadMessage]) {
        let slack = &self.features.slack;
        if slack.open.as_deref() != Some(id) {
            return;
        }
        let latest = |list: &[SlackThreadMessage]| {
            list.iter()
                .rev()
                .find(|m| !m.is_self)
                .map(|m| m.message.ts.clone())
        };
        let Some(before) = slack.conversations.get(id).map(|list| latest(list)) else {
            return;
        };
        if latest(messages) == before {
            return;
        }
        let reply = messages.iter().rev().find(|m| !m.is_self);
        let (Some(reply), Some(thread)) = (reply, self.slack_thread(id)) else {
            return;
        };
        let author = slack_author_name(reply, thread);
        let text = match reply.message.text.as_str() {
            "" => "Has a file",
            text => text,
        };
        self.features.slack.announcement = format!("{author}: {text}");
    }

    pub(crate) fn apply_slack(&mut self, action: SlackAction) -> Option<BackendEffect> {
        match action {
            SlackAction::Open(id) => {
                let divider = self.slack_thread(&id)?.last_read_ts.clone();
                self.features.slack.open = Some(id.clone());
                self.features.slack.announcement.clear();
                self.features.slack.divider_ts = divider;
                self.features.slack.stop_error = None;
                return self.request(SlackCommand::Messages { id });
            }
            SlackAction::Back => self.features.slack.open = None,
            SlackAction::Retry(id) => {
                self.features.slack.paused_until = 0;
                self.features.slack.errors.remove(&id);
                return self.request(SlackCommand::Messages { id });
            }
            SlackAction::Draft { id, text } => {
                self.features.slack.send_errors.remove(&id);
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
                self.features.slack.send_errors.remove(&id);
                return self.request(command);
            }
            SlackAction::ToggleWatch => {
                self.features.slack.watch_open = !self.features.slack.watch_open;
                self.features.slack.watch_error = None;
            }
            SlackAction::Watch(url) => {
                let url = url.trim().to_string();
                let command = SlackCommand::Watch { url };
                if matches!(&command, SlackCommand::Watch { url } if url.is_empty())
                    || self.is_loading(command.clone())
                {
                    return None;
                }
                self.features.slack.watch_error = None;
                return self.request(command);
            }
            SlackAction::StopWatching(id) => {
                self.features.slack.stop_error = None;
                return self.request(SlackCommand::Unwatch { id });
            }
            SlackAction::ToggleTick { id, ts } => {
                toggle(self.features.slack.ticked.entry(id).or_default(), ts);
            }
            SlackAction::Add { id, target, done } => {
                return self.add_slack_messages(id, target, done);
            }
            SlackAction::SetPaneCollapsed(collapsed) => {
                self.edit_prefs(|prefs| prefs.slack_pane_collapsed = collapsed);
            }
        }
        None
    }

    fn add_slack_messages(
        &mut self,
        id: String,
        target: SlackAddTarget,
        done: String,
    ) -> Option<BackendEffect> {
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
        self.features.slack.add_errors.remove(&id);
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
                return self.slack_messages_added(&id, &newest_ts, done);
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
                return self.slack_messages_added(&id, &newest_ts, done);
            }
        };
        if let Some(BackendEffect::Api(command)) = &effect {
            self.features.slack.deliveries.push(Delivery {
                slack_id: id,
                newest_ts,
                request_key: command.key(),
                done,
            });
        }
        effect
    }

    /// Marks messages as added here first, so a failed save cannot offer them again.
    fn slack_messages_added(
        &mut self,
        id: &str,
        newest_ts: &str,
        done: String,
    ) -> Option<BackendEffect> {
        self.features.slack.ticked.remove(id);
        self.features.slack.added.insert(id.to_string(), done);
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
            let errors = &mut self.features.slack.add_errors;
            errors.insert(delivery.slack_id, error.to_string());
            return;
        }
        let effect =
            self.slack_messages_added(&delivery.slack_id, &delivery.newest_ts, delivery.done);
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
        self.features.slack.loaded = true;
    }

    pub(crate) fn receive_slack_messages(
        &mut self,
        id: &str,
        thread: SlackThread,
        messages: Vec<SlackThreadMessage>,
    ) {
        self.receive_slack_thread(thread);
        self.announce_slack_reply(id, &messages);
        let newest = messages.last().map(|message| message.message.ts.clone());
        let shown = self.slack_panel_shown(self.features.slack.beside);
        let slack = &mut self.features.slack;
        slack.conversations.insert(id.to_string(), messages);
        slack.errors.remove(id);
        let on_screen = slack.open.as_deref() == Some(id) && shown;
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
        slack.send_errors.remove(id);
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
        slack.send_errors.remove(id);
        slack.add_errors.remove(id);
        slack.added.remove(id);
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
            self.enqueue(SettingsCommand::ExternalStatus {});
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
        if now < self.features.slack.paused_until {
            return;
        }
        // why: the pill counts unread replies, so threads are read while the panel is closed.
        let open = self.features.slack.open.clone();
        let open = open.filter(|_| self.slack_panel_shown(self.features.slack.beside));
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

pub fn slack_fits_beside(window_width: f32, window_height: f32) -> bool {
    compute_slack_panel_layout(window_width, window_height - TITLEBAR, 44.0, 100.0).inline
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::slack_reply_field;
    use roger_core::UiAction;
    use roger_protocol::{
        ApiCommand, ApiResponse, OrchTask, OrchTaskStatus, SlackMessage, SlackReply,
        SlackThreadResponse,
    };

    fn thread(id: &str) -> SlackThread {
        SlackThread {
            id: id.into(),
            channel_label: "support".into(),
            work_key: Some("PAY-7".into()),
            ..Default::default()
        }
    }

    fn said(ts: &str, text: &str) -> SlackThreadMessage {
        SlackThreadMessage {
            message: SlackMessage {
                ts: ts.into(),
                author: "Robin".into(),
                text: text.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn live() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:47999", false);
        state.connection = crate::ConnectionStatus::Connected;
        state.receive_slack_threads(vec![thread("s1")]);
        state.take_effects();
        state
    }

    fn sent(effect: Option<BackendEffect>) -> ApiCommand {
        match effect {
            Some(BackendEffect::Api(command)) => *command,
            other => panic!("expected one request, got {other:?}"),
        }
    }

    fn typed(state: &mut AppState, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: slack_reply_field("s1"),
            text: text.into(),
        });
    }

    fn act(state: &mut AppState, action: SlackAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    #[test]
    fn a_reply_sends_the_typed_text_and_a_refusal_keeps_it() {
        let mut state = live();
        assert_eq!(act(&mut state, SlackAction::Send("s1".into())), None);
        typed(&mut state, "  On it  ");
        let command = sent(act(&mut state, SlackAction::Send("s1".into())));
        let expected = SlackCommand::Reply {
            id: "s1".into(),
            text: "On it".into(),
        };
        assert_eq!(command, ApiCommand::from(expected));

        assert!(state.failure_handled(&command, &ApiError::local("not_in_channel")));
        assert_eq!(state.features.slack.send_errors["s1"], "not_in_channel");
        assert_eq!(state.features.slack.drafts["s1"], "  On it  ");
        typed(&mut state, "On it now");
        assert!(state.features.slack.send_errors.is_empty());
    }

    #[test]
    fn a_watched_link_opens_its_thread_and_a_refused_one_says_why() {
        let mut state = live();
        assert_eq!(act(&mut state, SlackAction::Watch("  ".into())), None);
        act(&mut state, SlackAction::ToggleWatch);
        let command = sent(act(&mut state, SlackAction::Watch(" https://x/y ".into())));
        let watch = SlackCommand::Watch {
            url: "https://x/y".into(),
        };
        assert_eq!(command, ApiCommand::from(watch));
        state.failure_handled(&command, &ApiError::local("Not a Slack link"));
        assert_eq!(
            state.features.slack.watch_error.as_deref(),
            Some("Not a Slack link")
        );

        let reply = SlackReply::Watch(Box::new(SlackThreadResponse {
            thread: thread("s2"),
        }));
        state.apply_response(&command, ApiResponse::Slack(reply));
        assert_eq!(state.features.slack.open.as_deref(), Some("s2"));
        assert!(!state.features.slack.watch_open);
        let messages = SlackCommand::Messages { id: "s2".into() };
        assert_eq!(
            state.take_effects(),
            [BackendEffect::Api(Box::new(messages.into()))]
        );
    }

    #[test]
    fn a_failed_stop_keeps_the_thread_and_shows_the_reason() {
        let mut state = live();
        let command = sent(act(&mut state, SlackAction::StopWatching("s1".into())));
        let unwatch = SlackCommand::Unwatch { id: "s1".into() };
        assert_eq!(command, ApiCommand::from(unwatch));
        state.failure_handled(&command, &ApiError::local("offline"));
        assert_eq!(state.features.slack.stop_error.as_deref(), Some("offline"));
        assert!(state.slack_thread("s1").is_some());
    }

    #[test]
    fn adding_sends_the_new_messages_to_the_thread_and_marks_them_once_it_arrived() {
        let mut state = live();
        state.receive_task(OrchTask {
            id: "t1".into(),
            title: "Retry payments".into(),
            work_key: Some("PAY-7".into()),
            status: OrchTaskStatus::Completed,
            ..Default::default()
        });
        assert_eq!(state.slack_add_offer("s1"), None);
        let messages = vec![said("10.000000", "It still fails")];
        state
            .features
            .slack
            .conversations
            .insert("s1".into(), messages);
        let offer = state.slack_add_offer("s1").unwrap();
        assert_eq!((offer.label.as_str(), offer.reason), ("Send to PAY-7", None));
        let (target, done) = offer.add.unwrap();

        let add = SlackAction::Add {
            id: "s1".into(),
            target,
            done,
        };
        let command = sent(act(&mut state, add.clone()));
        let ApiCommand::Task(TaskCommand::Send { task_id, body }) = &command else {
            panic!("not a follow-up: {command:?}");
        };
        assert_eq!(task_id, "t1");
        assert!(body.content.contains("It still fails"));
        assert!(state.is_adding_from_slack("s1"));
        assert_eq!(act(&mut state, add), None);

        state.settle_slack_delivery(&command.key(), None);
        assert_eq!(state.features.slack.added["s1"], "Sent to PAY-7");
        let marked = SlackCommand::MarkAdded {
            id: "s1".into(),
            ts: "10.000000".into(),
        };
        assert_eq!(
            state.take_effects(),
            [BackendEffect::Api(Box::new(marked.into()))]
        );
        assert_eq!(state.slack_add_offer("s1"), None);
    }

    #[test]
    fn read_only_mode_sends_nothing_to_slack() {
        let mut state = live();
        state.read_only = true;
        typed(&mut state, "hello");
        assert_eq!(act(&mut state, SlackAction::Send("s1".into())), None);
        assert_eq!(act(&mut state, SlackAction::Watch("u".into())), None);
        assert_eq!(act(&mut state, SlackAction::StopWatching("s1".into())), None);
    }

    #[test]
    fn threads_are_refreshed_while_the_panel_is_closed_and_read_while_it_is_open() {
        let mut state = live();
        state.features.slack.open = Some("s1".into());
        state.now_ms = 1_000_000;
        state.poll_slack();
        let refresh = SlackCommand::Refresh { id: "s1".into() };
        assert_eq!(
            state.take_effects(),
            [BackendEffect::Api(Box::new(refresh.into()))]
        );

        state.slack_panel_open = true;
        state.poll_slack();
        let read = SlackCommand::Messages { id: "s1".into() };
        assert_eq!(
            state.take_effects(),
            [BackendEffect::Api(Box::new(read.into()))]
        );
    }

    #[test]
    fn the_panel_beside_stays_collapsed_and_only_new_replies_are_announced() {
        let mut state = live();
        state.set_slack_room(1440.0, 900.0);
        assert!(state.slack_panel_shown(true));
        assert!(!state.slack_panel_shown(false));
        act(&mut state, SlackAction::SetPaneCollapsed(true));
        assert!(!state.slack_panel_shown(true));
        act(&mut state, SlackAction::SetPaneCollapsed(false));
        act(&mut state, SlackAction::Open("s1".into()));

        state.receive_slack_messages("s1", thread("s1"), vec![said("1", "First")]);
        assert_eq!(state.features.slack.announcement, "");
        let both = vec![said("1", "First"), said("2", "Second")];
        state.receive_slack_messages("s1", thread("s1"), both);
        assert!(state.features.slack.announcement.ends_with(": Second"));
    }
}
