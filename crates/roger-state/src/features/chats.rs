mod proposals;
mod quoting;
mod side_panel;
mod standalone;
mod terminal_tab;

pub use proposals::ThreadProposalEditDraft;
pub use side_panel::{ChatRow, ThreadBadge};
pub use standalone::ARCHIVED_CHATS_POPOVER;
pub use terminal_tab::{TerminalMachine, TerminalSessionRow};

use crate::client::ApiError;
use crate::events::upsert_by_id;
use crate::fields::chat_field;
use crate::{AppState, BackendEffect};
use roger_core::{ChatPane, ChatsAction, ComposerAction, UiCommand};
use roger_protocol::{
    ActiveStreamSnapshot, ArtifactCommand, BrowserScreenshot, ChatCommand, ChatMessage,
    ContextWindowUsage, OrchArtifactSideChat, OrchPlanSideChat, OrchStandaloneChat,
    OrchStandaloneChatStatus, OrchThreadProposal, PlanCommand, PlanEntry, SkillInfo, StreamCommand,
    StreamEvent, StreamSideChatBody, StreamTarget, ToolCallRecord,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

mod discussion;
use crate::logic::plan::decision_chat::DecisionChatReply;
pub use discussion::{discussion_target, Discussion, DiscussionScope, OUTCOME_FIELD};

const MAX_SCREENSHOTS: usize = 50;

/// why: marks a message shown before the backend has saved it.
pub(crate) const UNSAVED_PREFIX: &str = "u_";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveReply {
    pub prompt: Option<String>,
    pub text: String,
    pub thoughts: Vec<String>,
    pub tool_calls: Vec<ToolCallRecord>,
    pub plan: Vec<PlanEntry>,
    pub usage: Option<ContextWindowUsage>,
    pub started_at_ms: i64,
    /// why: the connection dropped, so this is all of the reply that will arrive.
    pub interrupted: bool,
    error: Option<String>,
    /// why: the socket's copy of a reply this app started is ignored.
    local: bool,
    stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteSource {
    pub text: String,
    pub region: Option<String>,
    pub decision_id: Option<String>,
    pub artifact_id: Option<String>,
    pub heading: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatsState {
    pub messages: Vec<ChatMessage>,
    pub(crate) live: HashMap<String, LiveReply>,
    // why: the reply that failed is gone, but its conversation still has to say why.
    errors: HashMap<String, String>,
    interrupted: HashMap<String, LiveReply>,
    // why: these errors stop being true once the backend is back.
    lost: HashSet<String>,
    pub discussion: Discussion,
    pub proposals: HashMap<String, DecisionChatReply>,
    pub drafts: HashMap<String, String>,
    pub plan_side_chats: Vec<OrchPlanSideChat>,
    pub artifact_side_chats: Vec<OrchArtifactSideChat>,
    pub active_plan_side_chat: HashMap<String, String>,
    pub active_artifact_side_chat: HashMap<String, String>,
    pub standalone_open: bool,
    pub chat_pane: ChatPane,
    pub archived_open: bool,
    pub rail_open: bool,
    pub selected_terminal: Option<String>,
    pub renaming_terminal: Option<String>,
    pub(crate) opening_reply: Option<String>,
    pub skills: Vec<SkillInfo>,
    pub screenshots: Vec<BrowserScreenshot>,
    pub editing_proposal: Option<ThreadProposalEditDraft>,
    pub starting_proposals: HashSet<String>,
    pub proposal_errors: HashMap<String, String>,
    pub live_proposals: HashMap<String, Vec<OrchThreadProposal>>,
    #[serde(skip)]
    pub quote_sources: HashMap<String, QuoteSource>,
    #[serde(skip)]
    pub highlighted_quote: Option<String>,
}

impl ChatsState {
    pub fn live_reply(&self, target: &StreamTarget) -> Option<&LiveReply> {
        self.live.get(&target.key())
    }

    pub fn reply_error(&self, target: &StreamTarget) -> Option<&str> {
        let key = target.key();
        let live = self.live.get(&key).and_then(|reply| reply.error.as_deref());
        live.or_else(|| self.errors.get(&key).map(String::as_str))
    }

    pub(crate) fn forget_lost_errors(&mut self) {
        for key in self.lost.drain() {
            self.errors.remove(&key);
        }
    }

    pub(crate) fn is_local(&self, target: &StreamTarget) -> bool {
        self.live_reply(target).is_some_and(|reply| reply.local)
    }
}

fn decode<T: DeserializeOwned>(value: Value, what: &str) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|error| tracing::warn!(%error, "ignoring a malformed {what}"))
        .ok()
}

fn upsert_tool_call(calls: &mut Vec<ToolCallRecord>, call: ToolCallRecord) {
    upsert_by_id(calls, call, |call| &call.id);
}

fn orchestrator(chat_id: String) -> StreamTarget {
    StreamTarget::Orchestrator { chat_id }
}

fn set_or_clear(map: &mut HashMap<String, String>, key: String, value: Option<String>) {
    match value {
        Some(value) => map.insert(key, value),
        None => map.remove(&key),
    };
}

impl AppState {
    /// why: the reply being written, or what was kept of one that was cut off.
    pub fn shown_reply(&self, target: &StreamTarget) -> Option<&LiveReply> {
        let chats = &self.features.chats;
        chats.live_reply(target).or_else(|| {
            let kept = chats.interrupted.get(&target.key())?;
            (!self.has_saved_reply(target)).then_some(kept)
        })
    }

    fn has_saved_reply(&self, target: &StreamTarget) -> bool {
        let chats = &self.features.chats;
        let role = match target {
            StreamTarget::Orchestrator { .. } => None,
            StreamTarget::DecisionChat { decision_id, .. } => self
                .decision_chats
                .get(decision_id)
                .and_then(|messages| messages.last())
                .map(|message| message.role.as_str()),
            StreamTarget::PlanSideChat { chat_id } => chats
                .plan_side_chats
                .iter()
                .find(|chat| chat.id == *chat_id)
                .and_then(|chat| chat.messages.last())
                .map(|message| message.role.as_str()),
            StreamTarget::ArtifactSideChat { chat_id } => chats
                .artifact_side_chats
                .iter()
                .find(|chat| chat.id == *chat_id)
                .and_then(|chat| chat.messages.last())
                .map(|message| message.role.as_str()),
            StreamTarget::StandaloneChat { chat_id } => self
                .standalone_chats
                .iter()
                .find(|chat| chat.id == *chat_id)
                .and_then(|chat| chat.messages.last())
                .map(|message| message.role.as_str()),
        };
        role.is_some_and(|role| role != "user")
    }

    pub(crate) fn apply_chats(&mut self, action: ChatsAction) -> Option<BackendEffect> {
        let chats = &mut self.features.chats;
        match action {
            ChatsAction::ShowPane(_)
            | ChatsAction::NewTerminal(_)
            | ChatsAction::SelectTerminal(_)
            | ChatsAction::CloseTerminal(_)
            | ChatsAction::StartTerminalRename(_)
            | ChatsAction::CommitTerminalRename
            | ChatsAction::CancelTerminalRename => return self.apply_terminal_tab(action),
            ChatsAction::Draft { target, text } => {
                chats.drafts.insert(target.key(), text);
            }
            ChatsAction::CreateStandalone(body) => {
                return self.request(ChatCommand::CreateStandalone { body });
            }
            ChatsAction::SendDiscussion {
                decision_id,
                question_id,
            } => return self.send_discussion(decision_id, question_id),
            ChatsAction::UseStarter { target, text } => {
                chats.drafts.insert(target.key(), text);
                let id = chat_field(&target);
                return Some(BackendEffect::Ui(UiCommand::Focus { id }));
            }
            ChatsAction::ToggleDiscussionContext {
                decision_id,
                question_id,
            } => self.toggle_discussion_context(&decision_id, question_id.as_deref()),
            ChatsAction::AskClearDiscussion {
                decision_id,
                question_id,
            } => self.arm_clear_discussion(&decision_id, question_id.as_deref()),
            ChatsAction::CancelClearDiscussion => self.disarm_clear_discussion(),
            ChatsAction::ClearDiscussion {
                decision_id,
                question_id,
            } => return self.clear_discussion(decision_id, question_id),
            ChatsAction::EditOutcome {
                decision_id,
                question_id,
                message_id,
            } => return self.edit_outcome(&decision_id, question_id.as_deref(), message_id),
            ChatsAction::CancelOutcomeEdit => self.cancel_outcome_edit(),
            ChatsAction::ApplyOutcome {
                decision_id,
                question_id,
                message_id,
                apply,
            } => self.apply_outcome(&decision_id, question_id.as_deref(), &message_id, apply),
            ChatsAction::SetStandaloneOpen(true) => self.show_chat_card(),
            ChatsAction::SetStandaloneOpen(false) => self.close_chat_card(),
            ChatsAction::NewStandaloneTab => return self.new_standalone_chat(),
            ChatsAction::ToggleArchivedChats => chats.archived_open = !chats.archived_open,
            ChatsAction::ToggleChatRail => chats.rail_open = !chats.rail_open,
            ChatsAction::SendStandalone { chat_id, starter } => {
                return self.send_standalone(chat_id, starter);
            }
            ChatsAction::StartThread { chat_id } => return self.start_thread_from_chat(&chat_id),
            ChatsAction::Quote {
                field,
                text,
                at,
                region,
            } => return self.quote_passage(field, &text, at, region),
            ChatsAction::JumpToQuote {
                quote,
                region,
                decision_id,
                artifact_id,
                heading,
            } => return self.jump_to_quote(quote, region, decision_id, artifact_id, heading),
            ChatsAction::SideChatOnPassage { decision_id, text } => {
                return self.side_chat_on_passage(decision_id, &text);
            }
            ChatsAction::SideChatFromChat { chat_id, text } => {
                return self.side_chat_from_chat(chat_id, &text);
            }
            ChatsAction::SelectPlanSideChat {
                decision_id,
                chat_id,
            } => {
                set_or_clear(
                    &mut chats.active_plan_side_chat,
                    decision_id.clone(),
                    chat_id,
                );
                if self.features.cards.listed_side_chats.insert(decision_id.clone()) {
                    return self.request(PlanCommand::ListSideChats { decision_id });
                }
            }
            ChatsAction::SelectArtifactSideChat {
                artifact_id,
                chat_id,
            } => {
                set_or_clear(
                    &mut chats.active_artifact_side_chat,
                    artifact_id.clone(),
                    chat_id,
                );
                return self.request(ArtifactCommand::ListSideChats { artifact_id });
            }
            ChatsAction::RetryStream { target } => return self.retry_stream(target),
            ChatsAction::EditThreadProposal { proposal_id } => {
                return self.edit_thread_proposal(proposal_id);
            }
            ChatsAction::CancelThreadProposalEdit => self.cancel_thread_proposal_edit(),
            ChatsAction::SetThreadProposalProject {
                proposal_id,
                project_id,
            } => self.set_thread_proposal_project(proposal_id, project_id),
            ChatsAction::SetThreadProposalWorkType {
                proposal_id,
                work_type,
            } => return self.set_thread_proposal_work_type(proposal_id, work_type),
            ChatsAction::SetThreadProposalSlot {
                proposal_id,
                routing_slot,
            } => return self.set_thread_proposal_slot(proposal_id, routing_slot),
            ChatsAction::RemoveThreadProposalBlocker {
                proposal_id,
                blocker_id,
            } => return self.remove_thread_proposal_blocker(proposal_id, blocker_id),
            ChatsAction::SetThreadProposalNode {
                proposal_id,
                node_id,
            } => return self.set_thread_proposal_node(proposal_id, node_id),
            ChatsAction::SaveThreadProposal { proposal_id, start } => {
                return self.save_thread_proposal(proposal_id, start);
            }
            ChatsAction::StartThreadProposal { proposal_id } => {
                return self.start_thread_proposal(proposal_id);
            }
            ChatsAction::DismissThreadProposal {
                proposal_id,
                dismissed,
            } => return self.dismiss_thread_proposal(proposal_id, dismissed),
        }
        None
    }

    pub fn can_retry_reply(&self, target: &StreamTarget) -> bool {
        let chats = &self.features.chats;
        if chats.reply_error(target).is_none() || chats.live_reply(target).is_some() {
            return false;
        }
        match target {
            StreamTarget::Orchestrator { .. } => false,
            StreamTarget::DecisionChat {
                decision_id,
                question_id,
            } => {
                let qid = question_id.as_deref().unwrap_or_default();
                self.decision_by_id(decision_id)
                    .is_some_and(|d| d.status == "pending")
                    && self
                        .decision_chats
                        .get(decision_id)
                        .and_then(|messages| {
                            messages.iter().rev().find(|m| m.question_id == qid)
                        })
                        .is_some_and(|m| m.role == "user")
            }
            StreamTarget::PlanSideChat { chat_id } => chats
                .plan_side_chats
                .iter()
                .find(|chat| chat.id == *chat_id && chat.status == "open")
                .and_then(|chat| chat.messages.last())
                .is_some_and(|m| m.role == "user"),
            StreamTarget::ArtifactSideChat { chat_id } => chats
                .artifact_side_chats
                .iter()
                .find(|chat| chat.id == *chat_id && chat.status == "open")
                .and_then(|chat| chat.messages.last())
                .is_some_and(|m| m.role == "user"),
            StreamTarget::StandaloneChat { chat_id } => self
                .standalone_chats
                .iter()
                .find(|chat| chat.id == *chat_id && chat.status == OrchStandaloneChatStatus::Open)
                .and_then(|chat| chat.messages.last())
                .is_some_and(|m| m.role == "user"),
        }
    }

    fn retry_stream(&mut self, target: StreamTarget) -> Option<BackendEffect> {
        if !self.can_retry_reply(&target) {
            return None;
        }
        match target {
            StreamTarget::Orchestrator { .. } => None,
            StreamTarget::DecisionChat {
                decision_id,
                question_id,
            } => self.retry_discussion(decision_id, question_id),
            StreamTarget::PlanSideChat { chat_id } => {
                let chat = self
                    .features
                    .chats
                    .plan_side_chats
                    .iter()
                    .find(|c| c.id == chat_id && c.status == "open")?;
                let decision_id = chat.decision_id.clone();
                let model = chat.model_override.clone();
                self.start_stream(StreamCommand::PlanSideChat {
                    decision_id,
                    chat_id,
                    body: StreamSideChatBody {
                        content: String::new(),
                        model_override: Some(model),
                        retry: true,
                        ..Default::default()
                    },
                })
            }
            StreamTarget::ArtifactSideChat { chat_id } => {
                let chat = self
                    .features
                    .chats
                    .artifact_side_chats
                    .iter()
                    .find(|c| c.id == chat_id && c.status == "open")?;
                let artifact_id = chat.artifact_id.clone();
                let model = chat.model_override.clone();
                self.start_stream(StreamCommand::ArtifactSideChat {
                    artifact_id,
                    chat_id,
                    body: StreamSideChatBody {
                        content: String::new(),
                        model_override: Some(model),
                        retry: true,
                        ..Default::default()
                    },
                })
            }
            StreamTarget::StandaloneChat { chat_id } => {
                let model = self
                    .standalone_chats
                    .iter()
                    .find(|c| c.id == chat_id && c.status == OrchStandaloneChatStatus::Open)?
                    .model_override
                    .clone();
                self.start_stream(StreamCommand::StandaloneChat {
                    chat_id,
                    body: StreamSideChatBody {
                        content: String::new(),
                        model_override: Some(model),
                        retry: true,
                        ..Default::default()
                    },
                })
            }
        }
    }

    pub(crate) fn start_stream(&mut self, mut command: StreamCommand) -> Option<BackendEffect> {
        if self.block_if_read_only("sending the message") {
            return None;
        }
        if !self.connection.is_live() {
            self.set_info_toast("Connect to Roger to send messages");
            return None;
        }
        let target = command.target();
        if self.features.chats.live_reply(&target).is_some() {
            self.set_warning_toast("Wait for the reply to finish, or stop it first");
            return None;
        }
        let retrying = command.is_retry();
        if !retrying && !matches!(target, StreamTarget::Orchestrator { .. }) {
            if let Some(blocker) = self.attachments_blocker(&target.key()) {
                self.set_warning_toast(blocker);
                return None;
            }
            command.attach(self.ready_attachments(&target.key()));
            self.features.composer.extras.remove(&target.key());
        }
        if !retrying {
            self.features.chats.drafts.remove(&target.key());
        }
        self.features.chats.errors.remove(&target.key());
        self.features.chats.interrupted.remove(&target.key());
        self.features.chats.lost.remove(&target.key());
        let reply = LiveReply {
            prompt: (!retrying).then(|| command.content().to_string()),
            started_at_ms: self.now_ms,
            local: true,
            ..Default::default()
        };
        self.features.chats.live.insert(target.key(), reply);
        Some(BackendEffect::Stream(Box::new(command)))
    }

    pub(crate) fn stop_stream(&mut self, target: StreamTarget) -> Option<BackendEffect> {
        match target {
            StreamTarget::Orchestrator { .. } => self.apply_composer(ComposerAction::StopReply),
            StreamTarget::PlanSideChat { chat_id } => self.stop_plan_side_chat(chat_id),
            _ => self
                .features
                .chats
                .is_local(&target)
                .then_some(BackendEffect::StopStream(target)),
        }
    }

    pub fn apply_stream_event(&mut self, target: &StreamTarget, event: StreamEvent) {
        self.bump_rev();
        let key = target.key();
        let mut reply = self.features.chats.live.get_mut(&key);
        match event {
            StreamEvent::UserMessage(message) => {
                if let Some(reply) = &mut reply {
                    reply.prompt = None;
                }
                self.side_chat_quotes_delivered(target);
                self.store_message(target, message, true);
            }
            StreamEvent::Done { message, side_chat } => {
                self.features.chats.live_proposals.remove(&key);
                if let Some(side_chat) = side_chat {
                    self.store_side_chat(target, side_chat);
                } else if let Some(message) = message {
                    self.store_message(target, message, false);
                }
            }
            StreamEvent::ThreadProposal(proposal) => {
                let list = self.features.chats.live_proposals.entry(key).or_default();
                upsert_by_id(list, *proposal, |p| &p.id);
            }
            StreamEvent::LiveEdit { side_chat } => self.store_side_chat(target, side_chat),
            StreamEvent::ChatUpdated(chat) => self.receive_chat(*chat),
            StreamEvent::Unknown { name, .. } => {
                tracing::debug!(%name, "ignoring an unknown reply event");
            }
            event => {
                let Some(reply) = reply else {
                    return;
                };
                match event {
                    StreamEvent::Delta(text) => reply.text.push_str(&text),
                    StreamEvent::Thought(text) => reply.thoughts.push(text),
                    StreamEvent::ToolCall(call) => upsert_tool_call(&mut reply.tool_calls, *call),
                    StreamEvent::Plan(entries) => reply.plan = entries,
                    StreamEvent::Usage(usage) => reply.usage = Some(usage),
                    StreamEvent::Error(error) => reply.error = Some(error),
                    _ => {}
                }
            }
        }
        if let StreamTarget::DecisionChat { decision_id, .. } = target {
            self.show_decision_chat(decision_id);
        }
    }

    pub fn apply_stream_end(&mut self, target: &StreamTarget, result: Result<(), ApiError>) {
        self.bump_rev();
        self.features.chats.live_proposals.remove(&target.key());
        let Some(mut reply) = self.features.chats.live.remove(&target.key()) else {
            return;
        };
        let lost_connection = result.is_err();
        let error = reply
            .error
            .take()
            .or_else(|| result.err().map(|error| error.message))
            .filter(|_| !reply.stopped);
        if let StreamTarget::Orchestrator { chat_id } = target {
            self.finish_outgoing(error, lost_connection);
            self.enqueue(ChatCommand::Messages {
                chat_id: chat_id.clone(),
            });
            self.drain_queue();
            return;
        }
        let Some(error) = error else {
            return;
        };
        self.features.chats.errors.insert(target.key(), error.clone());
        if lost_connection {
            self.features.chats.lost.insert(target.key());
            if !reply.text.is_empty() {
                let kept = LiveReply {
                    prompt: None,
                    interrupted: true,
                    local: false,
                    ..reply.clone()
                };
                self.features.chats.interrupted.insert(target.key(), kept);
            }
        } else {
            self.report_chat_stream_error(target, &error);
        }
        match reply.prompt {
            Some(prompt) => {
                self.drop_unsaved_message(target);
                let draft = self.features.chats.drafts.entry(target.key()).or_default();
                if draft.trim().is_empty() {
                    *draft = prompt;
                }
                self.set_error_toast_no_autofix(format!("Not sent: {error}"));
            }
            None => self.set_error_toast_no_autofix(format!("The reply stopped: {error}")),
        }
    }

    pub fn apply_stream_stopped(&mut self, target: &StreamTarget) {
        if let Some(reply) = self.features.chats.live.get_mut(&target.key()) {
            reply.stopped = true;
        }
        self.apply_stream_end(target, Ok(()));
    }

    fn store_message(&mut self, target: &StreamTarget, message: Value, from_user: bool) {
        match target {
            StreamTarget::Orchestrator { .. } => {
                let Some(message) = decode::<ChatMessage>(message, "chat message") else {
                    return;
                };
                if from_user {
                    if let Some(sending) = &mut self.features.composer.sending {
                        sending.accepted = true;
                        let turn_id = sending.id.clone();
                        self.bind_reply_turn(&turn_id, &message.id);
                        self.settle_quick_send(&turn_id, Ok(()));
                    }
                }
                self.receive_message(message);
            }
            StreamTarget::DecisionChat { decision_id, .. } => {
                if from_user {
                    self.drop_unsaved_message(target);
                }
                if let Some(message) = decode(message, "discussion message") {
                    let messages = self.decision_chats.entry(decision_id.clone()).or_default();
                    upsert_by_id(messages, message, |message| &message.id);
                    self.show_decision_chat(decision_id);
                }
            }
            StreamTarget::PlanSideChat { chat_id } => {
                let chats = &mut self.features.chats.plan_side_chats;
                let chat = chats.iter_mut().find(|chat| chat.id == *chat_id);
                if let (Some(chat), Some(message)) = (chat, decode(message, "side chat message")) {
                    upsert_by_id(&mut chat.messages, message, |message| &message.id);
                }
            }
            StreamTarget::ArtifactSideChat { chat_id } => {
                let chats = &mut self.features.chats.artifact_side_chats;
                let chat = chats.iter_mut().find(|chat| chat.id == *chat_id);
                if let (Some(chat), Some(message)) = (chat, decode(message, "side chat message")) {
                    upsert_by_id(&mut chat.messages, message, |message| &message.id);
                }
            }
            StreamTarget::StandaloneChat { chat_id } => {
                let chat = self.standalone_chats.iter_mut().find(|c| c.id == *chat_id);
                if let (Some(chat), Some(message)) = (chat, decode(message, "chat message")) {
                    if from_user {
                        let messages = &mut chat.messages;
                        messages.retain(|message| !message.id.starts_with(UNSAVED_PREFIX));
                    }
                    upsert_by_id(&mut chat.messages, message, |message| &message.id);
                }
            }
        }
    }

    fn store_side_chat(&mut self, target: &StreamTarget, side_chat: Value) {
        match target {
            StreamTarget::PlanSideChat { .. } => {
                if let Some(chat) = decode(side_chat, "plan side chat") {
                    self.upsert_plan_side_chat(chat);
                }
            }
            StreamTarget::ArtifactSideChat { .. } => {
                if let Some(chat) = decode(side_chat, "artifact side chat") {
                    self.upsert_artifact_side_chat(chat);
                }
            }
            StreamTarget::StandaloneChat { .. } => {
                if let Some(chat) = decode::<OrchStandaloneChat>(side_chat, "chat") {
                    self.upsert_standalone_chat(chat);
                }
            }
            StreamTarget::Orchestrator { .. } | StreamTarget::DecisionChat { .. } => {}
        }
    }

    fn drop_unsaved_message(&mut self, target: &StreamTarget) {
        if let StreamTarget::DecisionChat { decision_id, .. } = target {
            if let Some(messages) = self.decision_chats.get_mut(decision_id) {
                messages.retain(|message| !message.id.starts_with(UNSAVED_PREFIX));
            }
            self.show_decision_chat(decision_id);
        }
        if let StreamTarget::StandaloneChat { chat_id } = target {
            if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == *chat_id) {
                chat.messages
                    .retain(|message| !message.id.starts_with(UNSAVED_PREFIX));
            }
        }
    }

    /// why: `None` when this app reads that reply directly, so it is not added twice.
    pub(crate) fn socket_reply(&mut self, chat_id: String) -> Option<&mut LiveReply> {
        let started_at_ms = self.now_ms;
        let reply = self
            .features
            .chats
            .live
            .entry(orchestrator(chat_id).key())
            .or_insert_with(|| LiveReply {
                started_at_ms,
                ..Default::default()
            });
        (!reply.local).then_some(reply)
    }

    pub(crate) fn add_socket_tool_call(&mut self, chat_id: String, call: ToolCallRecord) {
        if let Some(reply) = self.socket_reply(chat_id) {
            upsert_tool_call(&mut reply.tool_calls, call);
        }
    }

    pub(crate) fn clear_socket_streams(&mut self) {
        self.features.chats.live.retain(|_, reply| reply.local);
    }

    pub(crate) fn sync_active_streams(&mut self, snapshots: Vec<ActiveStreamSnapshot>) {
        self.clear_socket_streams();
        for snapshot in snapshots {
            self.receive_stream_snapshot(snapshot);
        }
    }

    pub(crate) fn receive_stream_snapshot(&mut self, snapshot: ActiveStreamSnapshot) {
        if let Some(reply) = self.socket_reply(snapshot.chat_id) {
            *reply = LiveReply {
                text: snapshot.content,
                thoughts: snapshot.thoughts,
                tool_calls: snapshot.tool_calls,
                plan: snapshot.plan,
                usage: snapshot.context_usage,
                started_at_ms: snapshot.started_at_ms,
                ..Default::default()
            };
        }
    }

    pub(crate) fn finish_socket_reply(&mut self, chat_id: String, message: Option<ChatMessage>) {
        let target = orchestrator(chat_id);
        if self.features.chats.is_local(&target) {
            return;
        }
        self.features.chats.live.remove(&target.key());
        if let Some(message) = message {
            self.receive_message(message);
        }
        self.clear_launch_echo();
        self.settle_reply_turns(false);
        self.drain_queue();
    }

    pub(crate) fn receive_message(&mut self, message: ChatMessage) {
        if self.chat.as_ref().is_some_and(|c| c.id == message.chat_id) {
            upsert_by_id(&mut self.features.chats.messages, message, |m| &m.id);
        }
    }

    /// why: keeps messages that arrived while the history was loading.
    pub(crate) fn receive_history(&mut self, chat_id: &str, mut loaded: Vec<ChatMessage>) {
        if self.chat.as_ref().is_none_or(|chat| chat.id != chat_id) {
            return;
        }
        let newest = loaded.last().map(|message| message.created_at.clone());
        for message in std::mem::take(&mut self.features.chats.messages) {
            let newer = newest
                .as_ref()
                .is_none_or(|newest| message.created_at > *newest);
            if message.chat_id == chat_id && newer && loaded.iter().all(|m| m.id != message.id) {
                loaded.push(message);
            }
        }
        self.features.chats.messages = loaded;
        self.settle_reply_turns(false);
    }

    pub(crate) fn upsert_plan_side_chat(&mut self, chat: OrchPlanSideChat) {
        let decision_id = chat.decision_id.clone();
        if !chat.working {
            self.features.cards.plan_side_chat_progress.remove(&chat.id);
        }
        let chats = &mut self.features.chats;
        if chat.status != "open" || chat.settled {
            let active = &mut chats.active_plan_side_chat;
            active.retain(|_, active_id| *active_id != chat.id);
        }
        crate::logic::plan::plan_side_chats::upsert_plan_side_chat(
            &mut chats.plan_side_chats,
            chat,
        );
        self.refresh_plan_view_if_active(&decision_id);
    }

    pub(crate) fn upsert_artifact_side_chat(&mut self, chat: OrchArtifactSideChat) {
        let chats = &mut self.features.chats;
        if chat.status != "open" {
            let active = &mut chats.active_artifact_side_chat;
            active.retain(|_, active_id| *active_id != chat.id);
        }
        let artifact_id = chat.artifact_id.clone();
        upsert_by_id(&mut chats.artifact_side_chats, chat, |chat| &chat.id);
        self.sync_design_content(&artifact_id);
    }

    /// why: a settled plan can no longer change, so replies still being written for it are stopped.
    pub(crate) fn stop_plan_side_chats(&mut self, decision_id: &str) {
        let chats = &self.features.chats;
        let effects: Vec<BackendEffect> = chats
            .plan_side_chats
            .iter()
            .filter(|chat| chat.decision_id == decision_id)
            .map(|chat| StreamTarget::PlanSideChat {
                chat_id: chat.id.clone(),
            })
            .filter(|target| chats.is_local(target))
            .map(BackendEffect::StopStream)
            .collect();
        self.pending_effects.extend(effects);
    }

    pub(crate) fn receive_screenshot(&mut self, screenshot: BrowserScreenshot) {
        let screenshots = &mut self.features.chats.screenshots;
        screenshots.push(screenshot);
        if screenshots.len() > MAX_SCREENSHOTS {
            screenshots.remove(0);
        }
    }
}
