use crate::logic::threads::thread_context::{build_reply_card_followup_prompt, PendingReplyTurn};
use crate::{AppState, BackendEffect};
use roger_core::{ComposerAction, NativeAction, UiAction};
use roger_protocol::{
    AttachedContextItem, Attachment, ChatCommand, LoopMode, OrchLoopConfig, SendChatMessageBody,
    StreamCommand, StreamTarget,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub const LAUNCHER_DRAFT: &str = "launcher";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UploadState {
    Uploading,
    Ready(Attachment),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingAttachment {
    pub key: String,
    pub name: String,
    pub state: UploadState,
}

/// Files and references attached to a message being written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftExtras {
    pub attachments: Vec<PendingAttachment>,
    pub context: Vec<AttachedContextItem>,
}

impl DraftExtras {
    fn ready_files(&self) -> Vec<Attachment> {
        self.attachments
            .iter()
            .filter_map(|attachment| match &attachment.state {
                UploadState::Ready(file) => Some(file.clone()),
                UploadState::Uploading | UploadState::Failed(_) => None,
            })
            .collect()
    }
}

/// A launcher message on its way to Roger.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outgoing {
    pub id: String,
    pub content: String,
    /// What the user typed, given back when the message cannot be sent.
    pub draft: String,
    pub extras: DraftExtras,
    pub node_id: Option<String>,
    pub accepted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposerState {
    /// By draft key: `launcher`, `decision:<id>`, a thread id or a chat's stream key.
    pub extras: HashMap<String, DraftExtras>,
    pub loop_config: Option<OrchLoopConfig>,
    pub node_id: Option<String>,
    pub reply_card_id: Option<String>,
    pub queue: Vec<Outgoing>,
    pub(crate) sending: Option<Outgoing>,
    pub failed: Option<Outgoing>,
    pub(crate) turns: Vec<PendingReplyTurn>,
    /// One line on what Roger last did, shown by the launcher.
    pub echo: Option<String>,
    pub(crate) picking: Option<String>,
    last_id: u64,
}

impl AppState {
    pub(crate) fn apply_composer(&mut self, action: ComposerAction) -> Option<BackendEffect> {
        match action {
            ComposerAction::AddFiles { draft, paths } => self.attach_files(draft, paths),
            ComposerAction::PickFiles { draft } => {
                self.features.composer.picking = Some(draft);
                return Some(BackendEffect::Native(NativeAction::PickFiles));
            }
            ComposerAction::RemoveAttachment { draft, key } => {
                let extras = self.features.composer.extras.get_mut(&draft)?;
                let index = extras.attachments.iter().position(|a| a.key == key)?;
                if let UploadState::Ready(file) = extras.attachments.remove(index).state {
                    return self.request(ChatCommand::DeleteAttachment {
                        filename: file.filename,
                    });
                }
            }
            ComposerAction::AttachContext { draft, item } => {
                let extras = self.features.composer.extras.entry(draft).or_default();
                extras.context.retain(|known| known.id != item.id);
                extras.context.push(item);
            }
            ComposerAction::RemoveContext { draft, id } => {
                if let Some(extras) = self.features.composer.extras.get_mut(&draft) {
                    extras.context.retain(|item| item.id != id);
                }
            }
            ComposerAction::SetLoop(config) => {
                self.features.composer.loop_config = config.filter(|c| c.mode != LoopMode::Off);
            }
            ComposerAction::SetNode(node_id) => self.features.composer.node_id = node_id,
            ComposerAction::ReplyToCard(card_id) => self.features.composer.reply_card_id = card_id,
            ComposerAction::RemoveQueued(id) => {
                let queue = &mut self.features.composer.queue;
                queue.retain(|message| message.id != id);
            }
            ComposerAction::RetryLast => {
                let mut message = self.features.composer.failed.take()?;
                message.accepted = false;
                return self.send_or_queue(message);
            }
            ComposerAction::StopReply => {
                let chat_id = self.chat.as_ref()?.id.clone();
                let target = StreamTarget::Orchestrator {
                    chat_id: chat_id.clone(),
                };
                let stop = self.request(ChatCommand::Stop { chat_id })?;
                if self.features.chats.is_local(&target) {
                    self.pending_effects.push(BackendEffect::StopStream(target));
                }
                return Some(stop);
            }
            ComposerAction::NewSession => return self.request(ChatCommand::ResetOrchestrator {}),
        }
        None
    }

    pub(crate) fn attach_files(&mut self, draft: String, paths: Vec<PathBuf>) {
        if self.block_if_read_only("attaching files") {
            return;
        }
        let is_demo = self.connection.is_demo();
        if !is_demo && !self.connection.is_live() {
            self.set_info_toast("Connect to Roger to attach files");
            return;
        }
        for path in paths {
            self.features.composer.last_id += 1;
            let key = format!("file-{}", self.features.composer.last_id);
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let extras = self.features.composer.extras.entry(draft.clone());
            extras.or_default().attachments.push(PendingAttachment {
                key: key.clone(),
                state: if is_demo {
                    UploadState::Ready(Attachment {
                        id: key.clone(),
                        original_name: name.clone(),
                        ..Default::default()
                    })
                } else {
                    UploadState::Uploading
                },
                name,
            });
            if is_demo {
                continue;
            }
            self.pending_effects.push(BackendEffect::Upload {
                draft: draft.clone(),
                key,
                path,
            });
        }
    }

    pub fn apply_upload(&mut self, draft: &str, key: &str, result: Result<Attachment, String>) {
        let slot = self
            .features
            .composer
            .extras
            .get_mut(draft)
            .and_then(|extras| extras.attachments.iter_mut().find(|a| a.key == key));
        match (slot, result) {
            (Some(slot), Ok(file)) => slot.state = UploadState::Ready(file),
            (Some(slot), Err(error)) => {
                let message = format!("Couldn't attach {}: {error}", slot.name);
                slot.state = UploadState::Failed(error);
                self.set_error_toast_no_autofix(message);
            }
            // why: it was removed while uploading, so its copy on disk is no longer wanted.
            (None, Ok(file)) => self.enqueue(ChatCommand::DeleteAttachment {
                filename: file.filename,
            }),
            (None, Err(_)) => {}
        }
        self.bump_rev();
    }

    pub fn ready_attachments(&self, draft: &str) -> Vec<Attachment> {
        let extras = self.features.composer.extras.get(draft);
        extras.map(DraftExtras::ready_files).unwrap_or_default()
    }

    /// Why a draft's files keep it from being sent.
    pub(crate) fn attachments_blocker(&self, draft: &str) -> Option<&'static str> {
        let attachments = &self.features.composer.extras.get(draft)?.attachments;
        attachments.iter().find_map(|a| match a.state {
            UploadState::Uploading => Some("Wait for the files to finish uploading"),
            UploadState::Failed(_) => Some("Remove the files that couldn't be attached first"),
            UploadState::Ready(_) => None,
        })
    }

    // --- Launcher ---

    pub fn is_roger_replying(&self) -> bool {
        self.chat.as_ref().is_some_and(|chat| {
            let target = StreamTarget::Orchestrator {
                chat_id: chat.id.clone(),
            };
            self.features.chats.live_reply(&target).is_some()
        })
    }

    pub(crate) fn submit_launcher(&mut self) -> Option<BackendEffect> {
        let draft = self.composer_text.trim().to_string();
        let extras = self.features.composer.extras.get(LAUNCHER_DRAFT);
        if draft.is_empty() && extras.is_none_or(|e| *e == DraftExtras::default()) {
            return None;
        }
        if self.block_if_read_only("dispatching message") {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(LAUNCHER_DRAFT) {
            self.set_warning_toast(blocker);
            return None;
        }
        if self.chat.is_none() {
            self.set_error_toast_no_autofix("Not sent: Roger hasn't loaded yet");
            return None;
        }
        let card_id = self.features.composer.reply_card_id.take();
        let card = card_id.as_ref().and_then(|id| {
            let cards = &self.features.cards.reply_cards;
            cards.iter().find(|card| card.id == *id)
        });
        let prompt = card.map_or_else(
            || draft.clone(),
            |card| build_reply_card_followup_prompt(card, &draft),
        );
        let mut content = self.with_target_project_prompt(&prompt);
        if self.autonomous_mode {
            content = format!("[Autonomous mode: full]\n{content}");
        }
        if let Some(config) = &self.features.composer.loop_config {
            let config = serde_json::to_string(config).expect("loop settings serialize");
            content = format!("[Loop config: {config}]\n{content}");
        }
        self.composer_text.clear();
        self.dispatched_messages.push(draft.clone());
        let extras = self
            .features
            .composer
            .extras
            .remove(LAUNCHER_DRAFT)
            .unwrap_or_default();
        let composer = &mut self.features.composer;
        composer.last_id += 1;
        composer.loop_config = None;
        composer.turns.push(PendingReplyTurn {
            id: format!("turn-{}", composer.last_id),
            target_reply_card_id: card_id,
            submitted_at_ms: self.now_ms,
            prompt_text: draft.clone(),
            attached_threads: extras.context.clone(),
            ..Default::default()
        });
        let message = Outgoing {
            id: format!("turn-{}", composer.last_id),
            content,
            draft,
            extras,
            node_id: composer.node_id.take(),
            accepted: false,
        };
        self.autonomous_mode = false;
        self.send_or_queue(message)
    }

    fn send_or_queue(&mut self, message: Outgoing) -> Option<BackendEffect> {
        if self.is_roger_replying() || self.features.composer.sending.is_some() {
            self.features.composer.queue.push(message);
            return None;
        }
        self.start_outgoing(message)
    }

    fn start_outgoing(&mut self, message: Outgoing) -> Option<BackendEffect> {
        let Some(chat) = self.chat.clone() else {
            self.return_to_launcher(message, "Roger hasn't loaded yet");
            return None;
        };
        let command = StreamCommand::Orchestrator {
            chat_id: chat.id,
            body: SendChatMessageBody {
                content: message.content.clone(),
                model: Some(chat.model).filter(|model| !model.is_empty()),
                agent_id: Some(chat.agent_id).filter(|agent| !agent.is_empty()),
                attachments: message.extras.ready_files(),
                context_items: message.extras.context.clone(),
                requested_node_id: message.node_id.clone(),
            },
        };
        self.features.composer.failed = None;
        self.features.composer.sending = Some(message);
        self.start_stream(command)
    }

    pub(crate) fn drain_queue(&mut self) {
        let waiting = self.features.composer.sending.is_some() || self.is_roger_replying();
        if waiting || self.features.composer.queue.is_empty() || !self.connection.is_live() {
            return;
        }
        let next = self.features.composer.queue.remove(0);
        let effect = self.start_outgoing(next);
        self.pending_effects.extend(effect);
    }

    /// A launcher message's stream ended. Without `accepted` the backend never saved the message.
    pub(crate) fn finish_outgoing(&mut self, error: Option<String>, lost_connection: bool) {
        let Some(message) = self.features.composer.sending.take() else {
            return;
        };
        let id = message.id.clone();
        let accepted = message.accepted;
        match error {
            Some(error) if !accepted => self.return_to_launcher(message, &error),
            // why: the reply may still be running, and the socket picks it up again.
            Some(_) if lost_connection => {
                self.set_error_toast_no_autofix("Lost the connection while Roger was replying");
                return;
            }
            Some(error) => {
                self.features.composer.failed = Some(message);
                self.push_toast(
                    format!("Roger couldn't reply: {error}"),
                    roger_core::ToastVariant::Error,
                    false,
                    Some(super::shell::ToastAction {
                        label: "Try again".to_string(),
                        action: Box::new(UiAction::from(ComposerAction::RetryLast)),
                    }),
                );
            }
            None => {}
        }
        if accepted {
            self.settle_reply_turns(true);
        } else {
            self.cancel_reply_turn(&id);
        }
    }

    fn return_to_launcher(&mut self, message: Outgoing, reason: &str) {
        self.cancel_reply_turn(&message.id);
        if self.composer_text.trim().is_empty() {
            self.composer_text = message.draft;
        } else {
            self.composer_text = format!("{}\n\n{}", message.draft, self.composer_text);
        }
        let extras = &mut self.features.composer.extras;
        let launcher = extras.entry(LAUNCHER_DRAFT.to_string()).or_default();
        launcher.attachments.extend(message.extras.attachments);
        launcher.context.extend(message.extras.context);
        self.set_error_toast_no_autofix(format!("Not sent: {reason}"));
    }
}
