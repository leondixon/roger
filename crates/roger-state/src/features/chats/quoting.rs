use crate::features::chats::QuoteSource;
use crate::logic::plan::inline_quote::{
    format_inline_quote, insert_inline_quote, INLINE_QUOTE_MAX_CHARS,
};
use crate::logic::plan::plan_replies::track_plan_quote;
use crate::logic::plan::plan_side_chats::derive_side_chat_tab_title;
use crate::logic::plan::standalone_chats::{
    derive_standalone_chat_title, STANDALONE_CHAT_TITLE_MAX,
};
use crate::{AppState, BackendEffect, DeckCardKind};
use roger_core::{TextInputTarget, UiAction, UiCommand};
use roger_protocol::{
    AttachedContextItem, ChatCommand, CreatePlanSideChatBody, CreateStandaloneChatBody,
    OrchStandaloneChatStatus, PlanCommand,
};

const TAB_TITLE_MAX: usize = 28;
const HEADING_NEEDLE: usize = 24;

fn clean_quote_needle(quote: &str) -> String {
    let trimmed = quote.trim();
    let trimmed = trimmed
        .strip_prefix('“')
        .and_then(|rest| rest.strip_suffix('”'))
        .unwrap_or(trimmed);
    trimmed
        .trim_end_matches('…')
        .trim_end_matches("...")
        .trim()
        .to_string()
}

fn section_heading(markdown: &str, passage: &str) -> Option<String> {
    let first = passage
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let needle: String = first.chars().take(HEADING_NEEDLE).collect();
    let at = markdown.find(&needle)?;
    let end = markdown[at..].find('\n').map_or(markdown.len(), |n| at + n);
    markdown[..end].lines().rev().find_map(|line| {
        let heading = line.strip_prefix('#')?.trim_start_matches('#').trim();
        (!heading.is_empty()).then(|| heading.to_string())
    })
}

impl AppState {
    pub(crate) fn quote_passage(
        &mut self,
        field: String,
        passage: &str,
        at: Option<(usize, usize)>,
        region: Option<String>,
    ) -> Option<BackendEffect> {
        if field == "launcher-input" && self.inspector_task_id.is_some() {
            self.apply_action_inner(UiAction::CloseInspector);
        }
        let current = self.field_value(&field).to_string();
        let at = at.filter(|&(start, end)| {
            start <= end && current.is_char_boundary(start) && current.is_char_boundary(end)
        });
        let edit = insert_inline_quote(&current, passage, at.map(|(start, end)| start..end))?;
        let from_side_chat = region
            .as_deref()
            .is_some_and(|r| r.starts_with("plan-side:") || r.starts_with("artifact-side:"));
        let plan_decision_id = (!from_side_chat)
            .then(|| {
                field
                    .strip_prefix("note:")
                    .map(str::to_string)
                    .or_else(|| {
                        field
                            .strip_prefix("step-note:")
                            .and_then(|rest| rest.split(':').next())
                            .map(str::to_string)
                    })
                    .or_else(|| {
                        self.selected_deck_card()
                            .filter(|card| card.kind == DeckCardKind::Plan)
                            .and_then(|card| card.decision_id)
                    })
            })
            .flatten();
        let mut resolved_heading = None;
        let mut tracked_decision_id = None;
        if let Some(decision_id) = plan_decision_id.as_deref() {
            if let Some(decision) = self.decision_by_id(decision_id).cloned() {
                if decision.kind == "plan" {
                    let heading = self
                        .plan_artifact(decision_id, &decision.task_id)
                        .and_then(|artifact| self.artifact_text(&artifact.id))
                        .and_then(|markdown| section_heading(markdown, passage));
                    resolved_heading = heading.clone();
                    tracked_decision_id = Some(decision_id.to_string());
                    if field.starts_with("note:") {
                        track_plan_quote(
                            &mut self.draft_mut(decision_id).quotes,
                            passage,
                            heading.as_deref(),
                        );
                    }
                }
            }
        }
        let label = format_inline_quote(passage, INLINE_QUOTE_MAX_CHARS);
        if !label.is_empty() {
            self.features.chats.quote_sources.insert(
                label,
                QuoteSource {
                    text: passage.trim().to_string(),
                    region,
                    decision_id: tracked_decision_id,
                    artifact_id: None,
                    heading: resolved_heading,
                },
            );
        }
        if field.ends_with("-note-input")
            || field.starts_with("note:")
            || field.starts_with("step-note:")
        {
            self.active_input = TextInputTarget::CardNote;
        }
        // why: an editor on screen places the caret itself; any other field is only text.
        let filled = match at {
            Some((start, end)) => {
                let kept = current.len() - end;
                Some(BackendEffect::Ui(UiCommand::InsertText {
                    id: field.clone(),
                    text: edit.text[start..edit.text.len() - kept].to_string(),
                    range: Some((start, end)),
                }))
            }
            None => self.apply_input(&field, edit.text),
        };
        self.pending_effects.extend(filled);
        self.pending_effects.extend([
            BackendEffect::Ui(UiCommand::Focus { id: field }),
            BackendEffect::Ui(UiCommand::ClearSelection),
        ]);
        None
    }

    pub(crate) fn seed_side_chat_quote(
        &mut self,
        field: &str,
        passage: &str,
        region: Option<String>,
        decision_id: Option<String>,
        artifact_id: Option<String>,
        heading: Option<String>,
    ) {
        let trimmed = passage.trim();
        if trimmed.is_empty() {
            return;
        }
        let current = self.field_value(field).to_string();
        let Some(edit) = insert_inline_quote(&current, trimmed, None) else {
            return;
        };
        let label = format_inline_quote(trimmed, INLINE_QUOTE_MAX_CHARS);
        if !label.is_empty() {
            self.features.chats.quote_sources.insert(
                label,
                QuoteSource {
                    text: trimmed.to_string(),
                    region,
                    decision_id,
                    artifact_id,
                    heading,
                },
            );
        }
        if let Some(effect) = self.apply_input(field, edit.text) {
            self.pending_effects.push(effect);
        }
    }

    pub(crate) fn side_chat_on_passage(
        &mut self,
        decision_id: String,
        passage: &str,
    ) -> Option<BackendEffect> {
        let highlight = passage.trim().to_string();
        let decision = self.decision_by_id(&decision_id)?;
        if decision.kind != "plan" || decision.status != "pending" || highlight.is_empty() {
            return None;
        }
        let plan = self
            .plan_artifact(&decision_id, &decision.task_id)
            .and_then(|artifact| self.artifact_text(&artifact.id));
        let heading = plan.and_then(|markdown| section_heading(markdown, &highlight));
        self.decision_discuss_open = false;
        self.features.cards.open_plan_reply.remove(&decision_id);
        self.plan_step = 0;
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::ClearSelection));
        let title = derive_side_chat_tab_title(&highlight, TAB_TITLE_MAX);
        self.request(PlanCommand::CreateSideChat {
            decision_id,
            body: CreatePlanSideChatBody {
                highlight_text: highlight,
                section_heading: heading,
                title: Some(title),
                question_id: None,
            },
        })
    }

    pub(crate) fn jump_to_quote(
        &mut self,
        quote: String,
        region: Option<String>,
        decision_id: Option<String>,
        artifact_id: Option<String>,
        heading: Option<String>,
    ) -> Option<BackendEffect> {
        let remembered = self.features.chats.quote_sources.get(quote.trim()).cloned();
        let remembered_side_chat = remembered.as_ref().is_some_and(|src| {
            src.decision_id.is_none()
                && src.artifact_id.is_none()
                && src.region.as_deref().is_some_and(|r| {
                    r.starts_with("plan-side:") || r.starts_with("artifact-side:")
                })
        });
        let mut full_text = remembered
            .as_ref()
            .map(|src| src.text.clone())
            .unwrap_or_else(|| quote.clone());
        let mut region = remembered.as_ref().and_then(|src| src.region.clone()).or(region);
        let mut decision_id = if remembered_side_chat {
            None
        } else {
            remembered
                .as_ref()
                .and_then(|src| src.decision_id.clone())
                .or(decision_id)
        };
        let artifact_id = if remembered_side_chat {
            None
        } else {
            remembered
                .as_ref()
                .and_then(|src| src.artifact_id.clone())
                .or(artifact_id)
        };
        let mut heading = remembered
            .as_ref()
            .and_then(|src| src.heading.clone())
            .or(heading);

        if !remembered_side_chat && decision_id.is_none() && artifact_id.is_none() {
            if let Some(card) = self
                .selected_deck_card()
                .filter(|card| card.kind == DeckCardKind::Plan)
            {
                let card_region = format!("card-passage:{}", card.id);
                if region.is_none() || region.as_deref() == Some(card_region.as_str()) {
                    decision_id = card.decision_id;
                    if region.is_none() {
                        region = Some(card_region);
                    }
                }
            }
        }

        if let Some(ref dec_id) = decision_id {
            if let Some(draft) = self.features.cards.drafts.get(dec_id) {
                if let Some(saved) = draft.quotes.iter().rev().find(|q| q.label == quote.trim()) {
                    if !saved.text.is_empty() {
                        full_text = saved.text.clone();
                    }
                    if heading.is_none() {
                        heading = saved.section_heading.clone();
                    }
                }
            }
            if remembered.is_none() {
                if let Some(chat) = self.features.chats.plan_side_chats.iter().find(|chat| {
                    chat.decision_id == *dec_id
                        && !chat.highlight_text.trim().is_empty()
                        && format_inline_quote(&chat.highlight_text, INLINE_QUOTE_MAX_CHARS)
                            == quote.trim()
                }) {
                    full_text = chat.highlight_text.clone();
                    if heading.is_none() {
                        heading = chat.section_heading.clone();
                    }
                }
            }
        }

        if let Some(ref art_id) = artifact_id {
            if remembered.is_none() {
                if let Some(anchor) = self
                    .features
                    .chats
                    .artifact_side_chats
                    .iter()
                    .filter(|chat| chat.artifact_id == *art_id)
                    .filter_map(|chat| chat.anchor.as_ref())
                    .find(|anchor| {
                        anchor.text.as_deref().is_some_and(|text| {
                            !text.trim().is_empty()
                                && format_inline_quote(text, INLINE_QUOTE_MAX_CHARS) == quote.trim()
                        })
                    })
                {
                    if let Some(text) = anchor.text.as_deref() {
                        full_text = text.to_string();
                    }
                    if heading.is_none() {
                        heading = anchor.section_heading.clone();
                    }
                }
            }
        }

        if remembered.is_none() && decision_id.is_none() && artifact_id.is_none() {
            if let Some(item) = self.active_standalone_chat().and_then(|chat| {
                chat.context_items.iter().find(|item| {
                    item.kind == "quote"
                        && !item.snippet.trim().is_empty()
                        && format_inline_quote(&item.snippet, INLINE_QUOTE_MAX_CHARS)
                            == quote.trim()
                })
            }) {
                full_text = item.snippet.clone();
                if !item.ref_id.is_empty() {
                    region = Some(format!("standalone-messages:{}", item.ref_id));
                }
            }
        }

        let needle = clean_quote_needle(&full_text);
        if needle.is_empty() && heading.is_none() {
            return None;
        }
        self.features.chats.highlighted_quote = (!needle.is_empty()).then(|| needle.clone());

        if let Some(artifact_id) = artifact_id {
            return self.show_passage(artifact_id, needle, heading);
        }

        if let Some(decision_id) = decision_id {
            self.features.cards.open_plan_reply.remove(&decision_id);
            self.decision_discuss_open = false;
            self.plan_step = 0;
            let matched_heading =
                self.focus_plan_quote_section(&decision_id, heading.as_deref(), &needle);
            let card_region = region.or_else(|| {
                self.selected_deck_card()
                    .map(|card| format!("card-passage:{}", card.id))
            });
            if let Some(region) = card_region {
                let mut texts = Vec::new();
                if !needle.is_empty() {
                    texts.push(needle);
                }
                if let Some(h) = matched_heading.or(heading) {
                    if !h.is_empty() {
                        texts.push(h);
                    }
                }
                if !texts.is_empty() {
                    return Some(BackendEffect::Ui(UiCommand::ScrollToText { region, texts }));
                }
            }
            return None;
        }

        let region = region?;
        if let Some(source_chat_id) = region.strip_prefix("standalone-messages:") {
            let source_open = self.standalone_chats.iter().any(|chat| {
                chat.id == source_chat_id && chat.status == OrchStandaloneChatStatus::Open
            });
            if source_open && self.active_standalone_chat_id.as_deref() != Some(source_chat_id) {
                self.active_standalone_chat_id = Some(source_chat_id.to_string());
                self.features.chats.standalone_open = true;
                self.features.chats.chat_pane = roger_core::ChatPane::Chat;
                self.canvas_mode = roger_core::CanvasMode::Cards;
            }
        }
        let mut texts = Vec::new();
        if !needle.is_empty() {
            texts.push(needle);
        }
        if let Some(h) = heading.filter(|h| !h.is_empty()) {
            texts.push(h);
        }
        (!texts.is_empty()).then_some(BackendEffect::Ui(UiCommand::ScrollToText { region, texts }))
    }

    pub(crate) fn side_chat_from_chat(
        &mut self,
        chat_id: String,
        passage: &str,
    ) -> Option<BackendEffect> {
        let highlight = passage.trim().to_string();
        if highlight.is_empty() {
            return None;
        }
        let source = self
            .standalone_chats
            .iter()
            .find(|chat| chat.id == chat_id && chat.status == OrchStandaloneChatStatus::Open)?
            .clone();
        let project_id = source
            .project_id
            .clone()
            .or_else(|| self.launcher_project_id());
        let mut context_items: Vec<AttachedContextItem> = source
            .context_items
            .into_iter()
            .filter(|item| item.kind != "quote")
            .collect();
        context_items.push(AttachedContextItem {
            id: format!("quote:{}", source.id),
            kind: "quote".to_string(),
            ref_id: source.id,
            title: source.title,
            snippet: highlight.clone(),
            ..AttachedContextItem::default()
        });
        let title = derive_standalone_chat_title(&highlight, STANDALONE_CHAT_TITLE_MAX);
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::ClearSelection));
        self.request(ChatCommand::CreateStandalone {
            body: CreateStandaloneChatBody {
                title: Some(title),
                project_id,
                model_override: source.model_override,
                context_items,
                seed_messages: Vec::new(),
            },
        })
    }
}
