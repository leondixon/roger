use crate::fields::{chat_field, standalone_tab};
use crate::logic::plan::standalone_chats::build_standalone_chat_handoff_prompt;
use crate::{AppState, BackendEffect, DeckCardKind, CHAT_CARD_ID};
use roger_core::{CanvasMode, CanvasStyle, ChatPane, DockAction, UiAction, UiCommand};
use roger_protocol::{
    ChatCommand, CreateStandaloneChatBody, OrchStandaloneChat, OrchStandaloneChatStatus,
    StreamCommand, StreamSideChatBody, StreamTarget,
};

pub const ARCHIVED_CHATS_POPOVER: &str = "standalone-archived-list";

impl AppState {
    pub(crate) fn close_archived_chats(&mut self) {
        let id = ARCHIVED_CHATS_POPOVER.to_string();
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::ClosePopover { id }));
    }

    pub fn chat_card_shown(&self) -> bool {
        self.features.chats.standalone_open
            && self.canvas_mode == CanvasMode::Cards
            && self
                .selected_deck_card()
                .is_some_and(|card| card.kind == DeckCardKind::Chat)
    }

    pub fn has_streaming_standalone_chat(&self) -> bool {
        self.open_standalone_chats().into_iter().any(|chat| {
            let target = StreamTarget::StandaloneChat {
                chat_id: chat.id.clone(),
            };
            self.features.chats.live_reply(&target).is_some()
        })
    }

    pub(crate) fn show_chat_card(&mut self) {
        self.features.chats.standalone_open = true;
        self.canvas_mode = CanvasMode::Cards;
        self.plan_step = 0;
        self.decision_discuss_open = false;
        self.close_card_menus();
        let cards = self.deck_cards();
        if let Some(index) = cards.iter().position(|card| card.id == CHAT_CARD_ID) {
            self.selected_deck_index = index;
            self.features.cards.viewed_card = Some((CHAT_CARD_ID.to_string(), index));
        }
        match self.features.chats.chat_pane {
            ChatPane::Chat => self.focus_chat_composer(),
            ChatPane::Terminal => self.focus_selected_terminal(),
        }
    }

    pub(crate) fn focus_chat_composer(&mut self) {
        if self.features.chats.chat_pane == ChatPane::Terminal {
            return;
        }
        let Some(chat) = self.active_standalone_chat() else {
            return;
        };
        let tab = standalone_tab(&chat.id);
        let id = chat_field(&StreamTarget::StandaloneChat {
            chat_id: chat.id.clone(),
        });
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::Focus { id }));
        // why: after the focus, which would otherwise ask for the field instead.
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::ScrollIntoView { id: tab }));
    }

    pub(crate) fn close_chat_card(&mut self) {
        let shown = self.chat_card_shown();
        self.features.chats.standalone_open = false;
        let orbit = matches!(
            self.canvas_style,
            CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
        );
        if shown && orbit && self.deck_cards().is_empty() {
            self.canvas_mode = CanvasMode::Orbit25;
        }
    }

    pub(crate) fn close_chat_card_if_empty(&mut self) {
        if self.features.chats.chat_pane == ChatPane::Chat
            && self.open_standalone_chats().is_empty()
        {
            self.close_chat_card();
        }
    }

    pub(crate) fn new_standalone_chat(&mut self) -> Option<BackendEffect> {
        self.request(ChatCommand::CreateStandalone {
            body: CreateStandaloneChatBody {
                project_id: self.launcher_project_id(),
                ..Default::default()
            },
        })
    }

    fn open_standalone_chat(&self, chat_id: &str) -> Option<&OrchStandaloneChat> {
        self.standalone_chats
            .iter()
            .find(|chat| chat.id == chat_id && chat.status == OrchStandaloneChatStatus::Open)
    }

    pub(crate) fn send_standalone(
        &mut self,
        chat_id: String,
        starter: Option<String>,
    ) -> Option<BackendEffect> {
        let model = self.open_standalone_chat(&chat_id)?.model_override.clone();
        let key = StreamTarget::StandaloneChat {
            chat_id: chat_id.clone(),
        }
        .key();
        let content = match &starter {
            Some(prompt) => prompt.clone(),
            None => {
                let draft = self.features.chats.drafts.get(&key);
                draft.map_or("", |draft| draft.trim()).to_string()
            }
        };
        let extras = self.features.composer.extras.get(&key);
        if content.is_empty() && extras.is_none_or(|extras| extras.attachments.is_empty()) {
            return None;
        }
        // why: a suggested question must not use up what is already typed or attached.
        let kept = starter.is_some().then(|| {
            (
                self.features.chats.drafts.remove(&key),
                self.features.composer.extras.remove(&key),
            )
        });
        let effect = self.start_stream(StreamCommand::StandaloneChat {
            chat_id,
            body: StreamSideChatBody {
                content,
                model_override: Some(model),
                ..Default::default()
            },
        });
        if let Some((draft, extras)) = kept {
            if let Some(draft) = draft {
                self.features.chats.drafts.insert(key.clone(), draft);
            }
            if let Some(extras) = extras {
                self.features.composer.extras.insert(key, extras);
            }
        }
        effect
    }

    pub(crate) fn start_thread_from_chat(&mut self, chat_id: &str) -> Option<BackendEffect> {
        let chat = self.open_standalone_chat(chat_id)?;
        let prompt = build_standalone_chat_handoff_prompt(chat);
        let project = chat.project_id.clone();
        let threads: Vec<String> = chat
            .context_items
            .iter()
            .filter(|item| item.kind == "thread" && !item.ref_id.is_empty())
            .map(|item| item.ref_id.clone())
            .collect();
        self.close_chat_card();
        self.selected_project = project;
        for task_id in threads {
            let attach = UiAction::from(DockAction::Attach(task_id));
            self.apply_action_inner(attach);
        }
        if !prompt.is_empty() {
            let typed = self.composer_text.trim_end();
            self.composer_text = if typed.is_empty() {
                prompt
            } else {
                format!("{typed}\n\n{prompt}")
            };
        }
        Some(BackendEffect::Ui(UiCommand::Focus {
            id: "launcher-input".to_string(),
        }))
    }
}
