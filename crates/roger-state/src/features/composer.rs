use crate::logic::integrations::linear_mentions::{
    issue_code, linear_context_item, match_at_trigger, pending_linear_context_item,
    replace_linear_issue_urls,
};
use crate::logic::integrations::linear_pane::to_attachable_linear_issue;
use crate::logic::integrations::mcp_setup::is_mcp_secret_message;
use crate::logic::integrations::slash_skills::match_slash_trigger;
use crate::logic::integrations::tool_steps::is_internal_scheduler_tool_call;
use crate::logic::plan::inline_quote::delete_inline_quote_on_backspace;
use crate::logic::threads::thread_context::{build_reply_card_followup_prompt, PendingReplyTurn};
use crate::{AppState, BackendEffect};
use roger_core::{AnchorTo, ComposerAction, LinearAction, NativeAction, UiAction, UiCommand};
use roger_protocol::{
    AttachedContextItem, Attachment, AutonomyMode, ChatCommand, CheckoutState, LinearCommand,
    LinearIssue, LoopMode, OrchLoopConfig, Project, SendChatMessageBody, StreamCommand,
    StreamTarget, NO_REPO_PROJECT_ID,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub const LAUNCHER_DRAFT: &str = "launcher";
pub const LAUNCHER_REPO_FIELD: &str = "launcher-repo-id";
pub const LOOP_POPOVER: &str = "loop-popover";
pub const LOOP_TOGGLE: &str = "launcher-loop";
pub const LOOP_COMMAND_FIELD: &str = "loop-verify-command";
pub const LOOP_CRITERIA_FIELD: &str = "loop-criteria";
pub const LOOP_TIMEOUT_FIELD: &str = "loop-timeout";
const COMPOSER_FIELD: &str = "composer:";
const MENTION_SEARCH_DELAY_MS: i64 = 220;

pub fn composer_field(draft: &str) -> String {
    format!("{COMPOSER_FIELD}{draft}")
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoopDraft {
    pub mode: LoopMode,
    pub max_iterations: u32,
}

impl Default for LoopDraft {
    fn default() -> Self {
        Self {
            mode: LoopMode::ShellCheck,
            max_iterations: OrchLoopConfig::default().max_iterations,
        }
    }
}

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
    #[serde(default)]
    pub path: PathBuf,
    pub state: UploadState,
}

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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outgoing {
    pub id: String,
    pub content: String,
    /// why: given back to the user when the message cannot be sent.
    pub draft: String,
    pub extras: DraftExtras,
    pub node_id: Option<String>,
    #[serde(default)]
    pub repo_id: Option<String>,
    pub accepted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PendingHubAway {
    pub turn: PendingReplyTurn,
    pub content: String,
    pub draft: String,
    pub extras: DraftExtras,
    pub repo_id: Option<String>,
    pub reason: Option<String>,
}

fn is_auto_placement(node_id: Option<&str>) -> bool {
    node_id
        .map(str::trim)
        .is_none_or(|id| id.is_empty() || id.eq_ignore_ascii_case("auto"))
}

fn is_hub_away_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("hub")
        && [
            "away",
            "unreachable",
            "can't reach",
            "cannot reach",
            "offline",
            "timed out",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposerState {
    /// why: draft keys are `launcher`, `decision:<id>`, a thread id or a chat's stream key.
    pub extras: HashMap<String, DraftExtras>,
    pub loop_config: Option<OrchLoopConfig>,
    pub node_id: Option<String>,
    pub selected_repo: Option<(String, String)>,
    #[serde(skip)]
    pub repo_checkouts: HashMap<(String, String), CheckoutState>,
    pub reply_card_id: Option<String>,
    pub queue: Vec<Outgoing>,
    pub(crate) sending: Option<Outgoing>,
    pub failed: Option<Outgoing>,
    pub hub_away_prompt: Option<PendingHubAway>,
    pub(crate) turns: Vec<PendingReplyTurn>,
    pub echo: Option<String>,
    pub loop_draft: LoopDraft,
    pub secret_blocked: bool,
    mention_search: Option<(String, i64)>,
    pub(crate) picking: Option<String>,
    pub(crate) last_id: u64,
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
                extras.attachments.remove(index);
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
                return Some(close_loop_settings());
            }
            ComposerAction::EditLoop => return Some(self.edit_loop()),
            ComposerAction::LoopMode(mode) => self.features.composer.loop_draft.mode = mode,
            ComposerAction::LoopStep(by) => {
                let max = &mut self.features.composer.loop_draft.max_iterations;
                *max = max.saturating_add_signed(by).clamp(1, 25);
            }
            ComposerAction::ApplyLoop => return self.apply_loop(),
            ComposerAction::ToggleChat => return self.toggle_chat(),
            ComposerAction::RetryUpload { draft, key } => self.retry_upload(draft, &key),
            ComposerAction::Mention {
                field,
                draft,
                range,
                issue_id,
            } => {
                let issue = self.linear_issue(&issue_id)?;
                let item = linear_context_item(&issue);
                let text = format!("@{} ", issue_code(&issue));
                if !self.features.linear.issues.contains_key(&issue.id) {
                    self.enqueue(LinearCommand::Issue { id: issue.id });
                }
                self.apply_composer(ComposerAction::AttachContext { draft, item });
                return Some(BackendEffect::Ui(UiCommand::InsertText {
                    id: field,
                    text,
                    range: Some(range),
                }));
            }
            ComposerAction::SetNode(node_id) => self.features.composer.node_id = node_id,
            ComposerAction::SetAutonomy(mode) => self.set_launcher_autonomy(mode),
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
                self.features.composer.turns.clear();
                self.clear_launch_echo();
                let target = StreamTarget::Orchestrator {
                    chat_id: chat_id.clone(),
                };
                let stop = self.request(ChatCommand::Stop { chat_id })?;
                if self.features.chats.is_local(&target) {
                    self.pending_effects.push(BackendEffect::StopStream(target));
                }
                return Some(stop);
            }
            ComposerAction::NewSession => {
                self.features.composer.queue.clear();
                self.features.composer.turns.clear();
                self.clear_launch_echo();
                if self.is_roger_replying() {
                    if let Some(chat_id) = self.chat.as_ref().map(|chat| chat.id.clone()) {
                        let target = StreamTarget::Orchestrator {
                            chat_id: chat_id.clone(),
                        };
                        if self.features.chats.is_local(&target) {
                            self.pending_effects.push(BackendEffect::StopStream(target));
                        }
                        return self.request_batch([
                            ChatCommand::Stop { chat_id }.into(),
                            ChatCommand::ResetOrchestrator {}.into(),
                        ]);
                    }
                }
                return self.request(ChatCommand::ResetOrchestrator {});
            }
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
                path: path.clone(),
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
            let lines = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| {
                    name.strip_prefix("pasted-text-")?
                        .strip_suffix("-lines.txt")
                });
            if let Some(lines) = lines {
                self.set_info_toast(format!(
                    "Large paste attached as a text file ({lines} lines)"
                ));
            }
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

    fn retry_upload(&mut self, draft: String, key: &str) {
        if self.block_if_read_only("attaching files") || !self.connection.is_live() {
            return;
        }
        let extras = self.features.composer.extras.get_mut(&draft);
        let Some(slot) = extras.and_then(|e| e.attachments.iter_mut().find(|a| a.key == key))
        else {
            return;
        };
        if !matches!(slot.state, UploadState::Failed(_)) {
            return;
        }
        slot.state = UploadState::Uploading;
        let (key, path) = (slot.key.clone(), slot.path.clone());
        self.pending_effects
            .push(BackendEffect::Upload { draft, key, path });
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

    pub fn is_uploading(&self, draft: &str) -> bool {
        self.features
            .composer
            .extras
            .get(draft)
            .is_some_and(|extras| {
                extras
                    .attachments
                    .iter()
                    .any(|item| matches!(item.state, UploadState::Uploading))
            })
    }

    pub(crate) fn seed_attachments(&mut self, draft: &str, attachments: &[Attachment]) {
        if attachments.is_empty() {
            self.features.composer.extras.remove(draft);
            return;
        }
        let items = attachments
            .iter()
            .map(|att| PendingAttachment {
                key: format!("att-{}", att.id),
                name: if att.original_name.is_empty() {
                    att.filename.clone()
                } else {
                    att.original_name.clone()
                },
                path: PathBuf::new(),
                state: UploadState::Ready(att.clone()),
            })
            .collect();
        self.features.composer.extras.insert(
            draft.to_string(),
            DraftExtras {
                attachments: items,
                context: Vec::new(),
            },
        );
    }

    pub(crate) fn attachments_blocker(&self, draft: &str) -> Option<&'static str> {
        let attachments = &self.features.composer.extras.get(draft)?.attachments;
        attachments.iter().find_map(|a| match a.state {
            UploadState::Uploading => Some("Wait for the files to finish uploading"),
            UploadState::Failed(_) => Some("Remove the files that couldn't be attached first"),
            UploadState::Ready(_) => None,
        })
    }

    pub fn is_roger_replying(&self) -> bool {
        self.chat.as_ref().is_some_and(|chat| {
            let target = StreamTarget::Orchestrator {
                chat_id: chat.id.clone(),
            };
            self.features.chats.live_reply(&target).is_some()
        })
    }

    pub(crate) fn holds_back_secret(&mut self) -> bool {
        let secret = is_mcp_secret_message(&self.composer_text);
        self.features.composer.secret_blocked = secret;
        secret
    }

    pub(crate) fn submit_launcher(&mut self) -> Option<BackendEffect> {
        self.features.composer.hub_away_prompt = None;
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
        let repo_id = self.selected_launcher_repo_id();
        let node_id = self.launcher_node_id().map(str::to_string);
        let card_id = self.features.composer.reply_card_id.clone();
        let card = card_id.as_ref().and_then(|id| {
            let cards = &self.features.cards.reply_cards;
            cards.iter().find(|card| card.id == *id)
        });
        let prompt = card.map_or_else(
            || draft.clone(),
            |card| build_reply_card_followup_prompt(card, &draft),
        );
        let mut content = self.with_target_project_prompt(&prompt);
        match self.launcher_autonomy() {
            AutonomyMode::Off => {}
            AutonomyMode::Full => content = format!("[Autonomous mode: full]\n{content}"),
            AutonomyMode::Turbo => content = format!("[Autonomous mode: turbo]\n{content}"),
        }
        if let Some(config) = &self.features.composer.loop_config {
            let config = serde_json::to_string(config).expect("loop settings serialize");
            content = format!("[Loop config: {config}]\n{content}");
        }
        if self.is_member_hub_away() && is_auto_placement(node_id.as_deref()) {
            let extras = self
                .features
                .composer
                .extras
                .get(LAUNCHER_DRAFT)
                .cloned()
                .unwrap_or_default();
            let turn = PendingReplyTurn {
                target_reply_card_id: card_id,
                submitted_at_ms: self.now_ms,
                prompt_text: draft.clone(),
                attached_threads: extras.context.clone(),
                ..Default::default()
            };
            self.features.composer.hub_away_prompt = Some(PendingHubAway {
                turn,
                content,
                draft,
                extras,
                repo_id,
                reason: None,
            });
            return None;
        }
        self.features.composer.reply_card_id = None;
        self.composer_text.clear();
        self.forget_new_thread_draft();
        self.dispatched_messages.push(draft.clone());
        self.nod_roger();
        let extras = self
            .features
            .composer
            .extras
            .remove(LAUNCHER_DRAFT)
            .unwrap_or_default();
        let checking = extras.context.iter().any(|item| item.kind == "thread");
        let picked = self.features.composer.node_id.as_deref();
        if picked.is_some_and(|id| self.is_hub_node(id)) {
            self.features.composer.node_id = None;
        }
        let composer = &mut self.features.composer;
        composer.echo = Some(launch_echo(&draft, &extras, checking));
        composer.loop_config = None;
        let turn = PendingReplyTurn {
            target_reply_card_id: card_id,
            submitted_at_ms: self.now_ms,
            prompt_text: draft.clone(),
            attached_threads: extras.context.clone(),
            ..Default::default()
        };
        self.autonomous_mode = false;
        self.turbo_mode = false;
        self.dispatch_turn_with_repo(turn, content, draft, extras, node_id, repo_id)
    }

    pub(crate) fn start_hub_away_on_local(&mut self) -> Option<BackendEffect> {
        let pending = self.features.composer.hub_away_prompt.take()?;
        self.features.composer.reply_card_id = None;
        if self.composer_text.trim() == pending.draft.trim() {
            self.composer_text.clear();
        }
        self.forget_new_thread_draft();
        self.dispatched_messages.push(pending.draft.clone());
        self.nod_roger();
        self.features.composer.extras.remove(LAUNCHER_DRAFT);
        let checking = pending.extras.context.iter().any(|item| item.kind == "thread");
        self.features.composer.echo = Some(launch_echo(&pending.draft, &pending.extras, checking));
        self.features.composer.loop_config = None;
        self.autonomous_mode = false;
        self.turbo_mode = false;
        self.dispatch_turn_with_repo(
            pending.turn,
            pending.content,
            pending.draft,
            pending.extras,
            Some("local".to_string()),
            pending.repo_id,
        )
    }

    pub(crate) fn dismiss_hub_away_prompt(&mut self) {
        let Some(pending) = self.features.composer.hub_away_prompt.take() else {
            return;
        };
        if self.composer_text.trim().is_empty() && !pending.draft.trim().is_empty() {
            self.composer_text = pending.draft;
            let launcher = self
                .features
                .composer
                .extras
                .entry(LAUNCHER_DRAFT.to_string())
                .or_default();
            if launcher.attachments.is_empty() {
                launcher.attachments = pending.extras.attachments;
            }
            if launcher.context.is_empty() {
                launcher.context = pending.extras.context;
            }
        }
    }

    pub(crate) fn dispatch_turn(
        &mut self,
        turn: PendingReplyTurn,
        content: String,
        draft: String,
        extras: DraftExtras,
        node_id: Option<String>,
    ) -> Option<BackendEffect> {
        self.dispatch_turn_with_repo(turn, content, draft, extras, node_id, None)
    }

    fn dispatch_turn_with_repo(
        &mut self,
        mut turn: PendingReplyTurn,
        content: String,
        draft: String,
        extras: DraftExtras,
        node_id: Option<String>,
        repo_id: Option<String>,
    ) -> Option<BackendEffect> {
        let composer = &mut self.features.composer;
        composer.last_id += 1;
        turn.id = format!("turn-{}", composer.last_id);
        let message = Outgoing {
            id: turn.id.clone(),
            content,
            draft,
            extras,
            node_id,
            repo_id,
            accepted: false,
        };
        composer.turns.push(turn);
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
                repo_id: message.repo_id.clone(),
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

    /// why: without `accepted` the backend never saved the message.
    pub(crate) fn finish_outgoing(&mut self, error: Option<String>, lost_connection: bool) {
        let Some(message) = self.features.composer.sending.take() else {
            return;
        };
        let id = message.id.clone();
        let accepted = message.accepted;
        match error {
            Some(error) if !accepted => {
                if self.machine_role() == roger_protocol::MachineRole::Member
                    && is_auto_placement(message.node_id.as_deref())
                    && is_hub_away_error(&error)
                {
                    let turn = self
                        .features
                        .composer
                        .turns
                        .iter()
                        .find(|turn| turn.id == id)
                        .cloned()
                        .unwrap_or_else(|| PendingReplyTurn {
                            submitted_at_ms: self.now_ms,
                            prompt_text: message.draft.clone(),
                            attached_threads: message.extras.context.clone(),
                            ..Default::default()
                        });
                    self.cancel_reply_turn(&id);
                    self.features.composer.hub_away_prompt = Some(PendingHubAway {
                        turn,
                        content: message.content,
                        draft: message.draft,
                        extras: message.extras,
                        repo_id: message.repo_id,
                        reason: Some(error),
                    });
                    self.clear_launch_echo();
                    return;
                }
                // why: quick entry still holds this text, so the launcher must not get a copy.
                if !self.settle_quick_send(&id, Err(format!("Not sent: {error}"))) {
                    self.return_to_launcher(message, &error);
                }
            }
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
            None => {
                self.settle_quick_send(&id, Ok(()));
            }
        }
        self.clear_launch_echo();
        if accepted {
            self.settle_reply_turns(true);
        } else {
            self.cancel_reply_turn(&id);
        }
    }

    pub(crate) fn clear_launch_echo(&mut self) {
        let echo = &mut self.features.composer.echo;
        let pending = ["Dispatching:", "Checking:", "Replying:"];
        if echo
            .as_deref()
            .is_some_and(|line| pending.iter().any(|verb| line.starts_with(verb)))
        {
            *echo = None;
        }
    }

    fn return_to_launcher(&mut self, message: Outgoing, reason: &str) {
        let card_id = self
            .features
            .composer
            .turns
            .iter()
            .find(|turn| turn.id == message.id)
            .and_then(|turn| turn.target_reply_card_id.clone());
        self.cancel_reply_turn(&message.id);
        if self.features.composer.node_id.is_none() {
            let node_id = message.node_id.clone();
            self.features.composer.node_id = node_id.filter(|id| self.is_hub_node(id));
        }
        if let Some(card_id) = card_id {
            self.return_to_reply_card(&card_id, message.draft, message.extras);
            self.set_error_toast_no_autofix(format!("Not sent: {reason}"));
            return;
        }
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


impl AppState {
    fn composer_text_of(&self, id: &str) -> Option<&str> {
        Some(match id {
            "launcher-input" => &self.composer_text,
            "inspector-input" => &self.inspector_input_text,
            "discuss-input" => &self.discuss_input_text,
            _ if id.starts_with(COMPOSER_FIELD) => self.field_text(id),
            _ => return None,
        })
    }

    pub(crate) fn composer_typed(&mut self, id: &str, after: String) -> String {
        if id == LAUNCHER_REPO_FIELD {
            let project_id = self.selected_launcher_project().map(|p| p.id.clone());
            let repo_id = after.trim().to_string();
            self.features.composer.selected_repo = match (project_id, repo_id.is_empty()) {
                (Some(pid), false) => Some((pid, repo_id)),
                _ => None,
            };
            return after;
        }
        let Some(before) = self.composer_text_of(id) else {
            return after;
        };
        let typed = inserted_range(before, &after);
        if let Some(kept) = without_broken_quote(before, &after, typed.start) {
            return kept;
        }
        let secret_blocked = &mut self.features.composer.secret_blocked;
        if id == "launcher-input" && *secret_blocked && !is_mcp_secret_message(&after) {
            *secret_blocked = false;
        }
        if after[typed.clone()].contains("linear.app/") {
            return self.mention_pasted_links(id, after);
        }
        if let Some(trigger) = match_at_trigger(&after, typed.end) {
            let query = trigger.query.to_string();
            self.features.composer.mention_search = Some((query, self.now_ms));
            if self.linear_issues.is_empty() {
                let effect = self.load_linear_issues();
                self.pending_effects.extend(effect);
            }
        }
        if match_slash_trigger(&after, typed.end).is_some() && self.features.chats.skills.is_empty()
        {
            self.load_skills();
        }
        after
    }

    pub(crate) fn poll_mention_search(&mut self) {
        let due = self.features.composer.mention_search.as_ref();
        if due.is_none_or(|(_, typed_at)| self.now_ms - typed_at < MENTION_SEARCH_DELAY_MS) {
            return;
        }
        let search = self.features.composer.mention_search.take();
        if let Some((query, _)) = search.filter(|(query, _)| !query.is_empty()) {
            let effect = self.apply_linear(LinearAction::Search(query));
            self.pending_effects.extend(effect);
        }
    }

    fn load_skills(&mut self) {
        let chat = self.chat.as_ref();
        let command = ChatCommand::Skills {
            chat_id: chat.map(|chat| chat.id.clone()),
            project_id: self.launcher_project_id(),
            agent_id: chat
                .map(|chat| chat.agent_id.clone())
                .filter(|id| !id.is_empty()),
        };
        self.enqueue(command);
    }

    pub fn launcher_project_id(&self) -> Option<String> {
        let chosen = self.selected_project.as_deref()?;
        (chosen != NO_REPO_PROJECT_ID).then(|| chosen.to_string())
    }

    pub fn selected_launcher_project(&self) -> Option<&Project> {
        let chosen = self.selected_project.as_deref()?;
        if chosen == NO_REPO_PROJECT_ID {
            return None;
        }
        self.projects
            .iter()
            .find(|p| p.id == chosen || p.name.eq_ignore_ascii_case(chosen))
    }

    pub fn selected_launcher_repo_id(&self) -> Option<String> {
        let project = self.selected_launcher_project()?;
        if project.repos.len() <= 1 {
            return None;
        }
        if let Some((pid, rid)) = &self.features.composer.selected_repo {
            if pid == &project.id && project.repo_by_id(rid).is_some() {
                return Some(rid.clone());
            }
        }
        project.main_repo().map(|repo| repo.repo_id.clone())
    }

    pub fn repo_checkout_state(&self, repo_id: &str, node_id: &str) -> Option<&CheckoutState> {
        self.features
            .composer
            .repo_checkouts
            .get(&(repo_id.to_string(), node_id.to_string()))
    }

    fn mention_pasted_links(&mut self, id: &str, text: String) -> String {
        let replaced = replace_linear_issue_urls(&text);
        let draft = match id {
            "launcher-input" => Some(LAUNCHER_DRAFT.to_string()),
            "inspector-input" => self.inspector_task_id.clone(),
            "discuss-input" => self.discussion_key(),
            _ => id.strip_prefix(COMPOSER_FIELD).map(str::to_string),
        };
        let Some(draft) = draft else {
            return text;
        };
        for link in replaced.matches {
            let code = link.code.to_uppercase();
            let item = match self.linear_issue(&code) {
                Some(issue) => linear_context_item(&issue),
                None => {
                    self.enqueue(LinearCommand::Issue { id: code.clone() });
                    pending_linear_context_item(&code, &link.url, self.connection.is_live())
                }
            };
            self.apply_composer(ComposerAction::AttachContext {
                draft: draft.clone(),
                item,
            });
        }
        replaced.text
    }

    pub fn linear_issue(&self, reference: &str) -> Option<LinearIssue> {
        let linear = &self.features.linear;
        let matches = |id: &str, identifier: &str| {
            id == reference || identifier.eq_ignore_ascii_case(reference)
        };
        let known = |issue: &&LinearIssue| matches(&issue.id, &issue.identifier);
        let read = linear.issues.values().find(known);
        if let Some(issue) = read.or_else(|| linear.search_results.iter().find(known)) {
            return Some(issue.clone());
        }
        let assigned = self.linear_issues.iter();
        let mut assigned = assigned.filter(|issue| matches(&issue.id, &issue.identifier));
        assigned.next().map(to_attachable_linear_issue)
    }

    pub(crate) fn resolve_linear_context(&mut self, issue: &LinearIssue) {
        let item = linear_context_item(issue);
        for extras in self.features.composer.extras.values_mut() {
            for known in &mut extras.context {
                if known.kind == "linear" && known.id.eq_ignore_ascii_case(&item.id) {
                    *known = item.clone();
                }
            }
        }
    }


    fn toggle_chat(&mut self) -> Option<BackendEffect> {
        if self.chat_card_shown() {
            self.close_chat_card();
            return None;
        }
        if self.chat_pane() == roger_core::ChatPane::Terminal {
            self.show_chat_card();
            return None;
        }
        if let Some(chat_id) = self.active_standalone_chat().map(|chat| chat.id.clone()) {
            self.apply_action_inner(UiAction::SelectStandaloneChat(chat_id));
            self.show_chat_card();
            return None;
        }
        let effect = self.new_standalone_chat()?;
        self.show_chat_card();
        Some(effect)
    }

    fn edit_loop(&mut self) -> BackendEffect {
        let known = self.features.composer.loop_config.clone();
        let config = known.clone().unwrap_or_default();
        self.features.composer.loop_draft =
            known.map_or_else(LoopDraft::default, |config| LoopDraft {
                mode: config.mode,
                max_iterations: config.max_iterations,
            });
        for (field, text) in [
            (
                LOOP_COMMAND_FIELD,
                config.verify_command.unwrap_or_default(),
            ),
            (
                LOOP_CRITERIA_FIELD,
                config.check_criteria.unwrap_or_default(),
            ),
            (LOOP_TIMEOUT_FIELD, config.check_timeout_secs.to_string()),
        ] {
            self.features.shell.fields.insert(field.to_string(), text);
        }
        BackendEffect::Ui(UiCommand::TogglePopover {
            id: LOOP_POPOVER.to_string(),
            anchor: AnchorTo::Node(LOOP_TOGGLE.to_string()),
        })
    }

    pub fn loop_draft_config(&self) -> Option<OrchLoopConfig> {
        let draft = self.features.composer.loop_draft;
        let text = |field| {
            let text = self.field_text(field).trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let shell = draft.mode == LoopMode::ShellCheck;
        let verify_command = text(LOOP_COMMAND_FIELD).filter(|_| shell);
        if shell && verify_command.is_none() {
            return None;
        }
        let timeout = text(LOOP_TIMEOUT_FIELD).and_then(|text| text.parse::<u64>().ok());
        let defaults = OrchLoopConfig::default();
        Some(OrchLoopConfig {
            mode: draft.mode,
            max_iterations: draft.max_iterations,
            verify_command,
            check_criteria: text(LOOP_CRITERIA_FIELD).filter(|_| !shell),
            check_timeout_secs: timeout
                .unwrap_or(defaults.check_timeout_secs)
                .clamp(10, 1800),
            ..defaults
        })
    }

    fn apply_loop(&mut self) -> Option<BackendEffect> {
        let config = self.loop_draft_config()?;
        let was_off = self.features.composer.loop_config.is_none();
        self.features.composer.loop_config = Some(config);
        if was_off {
            self.autonomous_mode = true;
        }
        Some(close_loop_settings())
    }

    pub fn roger_status(&self) -> Option<String> {
        let chat_id = self.chat.as_ref()?.id.clone();
        let reply = self
            .features
            .chats
            .live_reply(&StreamTarget::Orchestrator { chat_id })?;
        let calls = || {
            let calls = reply.tool_calls.iter().rev();
            calls.filter(|call| !is_internal_scheduler_tool_call(call))
        };
        if let Some(label) = calls()
            .filter(|call| matches!(call.status.as_str(), "pending" | "in_progress" | "running"))
            .find_map(summarize_tool_call)
        {
            return Some(label);
        }
        if let Some(step) = reply
            .plan
            .iter()
            .find(|entry| entry.status.eq_ignore_ascii_case("in_progress"))
            .map(|entry| entry.content.trim())
            .filter(|content| !content.is_empty())
        {
            return Some(truncate_status(step, 72));
        }
        if let Some(thought) = reply
            .thoughts
            .iter()
            .rev()
            .flat_map(|t| t.lines().rev())
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            return Some(truncate_status(thought, 72));
        }
        if let Some(label) = calls().find_map(summarize_tool_call) {
            return Some(label);
        }
        Some(
            if reply.text.trim().is_empty() {
                "Thinking"
            } else {
                "Responding"
            }
            .to_string(),
        )
    }
}

fn truncate_status(text: &str, max_len: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max_len {
        return clean;
    }
    let prefix: String = clean.chars().take(max_len.saturating_sub(1)).collect();
    format!("{}…", prefix.trim_end())
}

fn summarize_tool_call(call: &roger_protocol::ToolCallRecord) -> Option<String> {
    Some(roger_protocol::format_tool_activity(call))
}

fn close_loop_settings() -> BackendEffect {
    BackendEffect::Ui(UiCommand::ClosePopover {
        id: LOOP_POPOVER.to_string(),
    })
}

fn launch_echo(draft: &str, extras: &DraftExtras, checking: bool) -> String {
    let files = extras.attachments.len();
    let label = if !draft.is_empty() {
        draft.to_string()
    } else if files > 0 {
        let plural = if files == 1 { "" } else { "s" };
        format!("Sent {files} attachment{plural}")
    } else {
        let first = extras.context.first().map(|item| item.title.clone());
        first.unwrap_or_else(|| "New thread".to_string())
    };
    let mut line: String = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 72 {
        line = line.chars().take(71).chain(['…']).collect();
    }
    let verb = if checking { "Checking" } else { "Dispatching" };
    format!("{verb}: {line}")
}

fn without_broken_quote(before: &str, after: &str, at: usize) -> Option<String> {
    let removed = before.len().checked_sub(after.len())?;
    let gone = before.get(at..at + removed)?;
    if gone.chars().count() != 1 || before[at + removed..] != after[at..] {
        return None;
    }
    let caret = at + removed;
    delete_inline_quote_on_backspace(before, caret..caret).map(|edit| edit.text)
}

fn inserted_range(before: &str, after: &str) -> std::ops::Range<usize> {
    let pairs = before.chars().zip(after.chars());
    let start: usize = pairs
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let pairs = before[start..]
        .chars()
        .rev()
        .zip(after[start..].chars().rev());
    let kept: usize = pairs
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    start..after.len() - kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_protocol::{
        Chat, CheckoutFailure, OrchEvent, ServerEvent, WorkspaceRepo,
    };

    fn multi_repo_project(id: &str, name: &str, repos: &[(&str, &str, bool)]) -> Project {
        Project {
            id: id.to_string(),
            name: name.to_string(),
            repos: repos
                .iter()
                .map(|(repo_id, github_repo, is_main)| WorkspaceRepo {
                    project_id: id.to_string(),
                    repo_id: (*repo_id).to_string(),
                    github_repo: Some((*github_repo).to_string()),
                    is_main: *is_main,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn repo_checkout_updated_tracks_state_by_repo_and_node() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r1".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Cloning {
                    phase: "Receiving objects".to_string(),
                    percent: Some(42),
                },
            },
        ));
        assert_eq!(
            state.repo_checkout_state("r1", "local"),
            Some(&CheckoutState::Cloning {
                phase: "Receiving objects".to_string(),
                percent: Some(42),
            })
        );
        assert_eq!(state.repo_checkout_state("r1", "worker-1"), None);

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r1".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Ready {
                    path: "/tmp/web".to_string(),
                    reused: false,
                },
            },
        ));
        assert_eq!(
            state.repo_checkout_state("r1", "local"),
            Some(&CheckoutState::Ready {
                path: "/tmp/web".to_string(),
                reused: false,
            })
        );

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "worker-1".to_string(),
                state: CheckoutState::Failed {
                    reason: CheckoutFailure::NoAccess,
                    message: "Permission denied".to_string(),
                },
            },
        ));
        assert_eq!(
            state.repo_checkout_state("r2", "worker-1"),
            Some(&CheckoutState::Failed {
                reason: CheckoutFailure::NoAccess,
                message: "Permission denied".to_string(),
            })
        );
    }

    #[test]
    fn multi_repo_workspace_defaults_to_main_resets_on_switch_and_sends_repo_id() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.chat = Some(Chat {
            id: "orch-chat".to_string(),
            is_orchestrator: true,
            ..Default::default()
        });
        state.projects = vec![
            multi_repo_project(
                "ws-1",
                "Platform",
                &[("r1", "acme/web", true), ("r2", "acme/api", false)],
            ),
            multi_repo_project(
                "ws-2",
                "Mobile",
                &[("r3", "acme/ios", true), ("r4", "acme/android", false)],
            ),
            multi_repo_project("ws-single", "Solo", &[("r5", "acme/solo", true)]),
        ];

        state.apply_action(UiAction::SelectProject(Some("ws-1".to_string())));
        assert_eq!(state.selected_launcher_repo_id().as_deref(), Some("r1"));

        state.apply_action(UiAction::InputChanged {
            id: LAUNCHER_REPO_FIELD.to_string(),
            text: "r2".to_string(),
        });
        assert_eq!(state.selected_launcher_repo_id().as_deref(), Some("r2"));

        state.composer_text = "Fix API pagination".to_string();
        let effect = state.apply_action(UiAction::SubmitComposer);
        match effect {
            Some(BackendEffect::Stream(cmd)) => match *cmd {
                StreamCommand::Orchestrator { body, .. } => {
                    assert_eq!(body.repo_id.as_deref(), Some("r2"));
                }
                other => panic!("expected Orchestrator stream, got {other:?}"),
            },
            other => panic!("expected Stream with repo_id, got {other:?}"),
        }

        state.apply_action(UiAction::SelectProject(Some("ws-2".to_string())));
        assert_eq!(state.selected_launcher_repo_id().as_deref(), Some("r3"));

        state.apply_action(UiAction::SelectProject(Some("ws-single".to_string())));
        assert_eq!(state.selected_launcher_repo_id(), None);
    }
}
