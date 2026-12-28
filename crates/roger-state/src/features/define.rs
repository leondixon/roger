use crate::{AppState, BackendEffect, DeckCardKind};
use roger_core::{
    ArtifactsAction, ChatsAction, DefineAction, DocumentAction, FeatureAction, NativeAction, Rect,
};
use roger_protocol::{ApiCommand, DefineRequest, DefineResponse, TaskCommand};
use serde::{Deserialize, Serialize};

const HEADING_NEEDLE: usize = 24;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DefineStatus {
    Loading,
    Ready(DefineResponse),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveDefine {
    pub request_id: u64,
    pub term: String,
    pub context_before: String,
    pub context_after: String,
    pub region: String,
    pub bounds: Rect,
    pub status: DefineStatus,
    pub can_side_chat: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DefineState {
    pub active: Option<ActiveDefine>,
    pub next_request_id: u64,
}

fn nearest_markdown_heading(markdown: &str, passage: &str) -> Option<String> {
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

fn infer_surface(region: &str, deck_kind: Option<DeckCardKind>) -> Option<String> {
    if region.starts_with("artifact-passage-") {
        Some("artifact".to_string())
    } else if region.starts_with("card-passage:") {
        let kind = match deck_kind {
            Some(DeckCardKind::Plan) => "plan",
            Some(DeckCardKind::Decision) => "decision",
            Some(DeckCardKind::Review) => "review",
            Some(DeckCardKind::Chat) => "chat",
            _ => "card",
        };
        Some(kind.to_string())
    } else if region.contains("diff") {
        Some("diff".to_string())
    } else if region.contains("chat") {
        Some("chat".to_string())
    } else if region.contains("file") {
        Some("file".to_string())
    } else if !region.trim().is_empty() {
        Some(region.trim().to_string())
    } else {
        None
    }
}

fn format_definition_copy(resp: &DefineResponse) -> String {
    let mut parts = Vec::new();
    let summary = resp.summary.trim();
    if !summary.is_empty() {
        parts.push(summary.to_string());
    }
    if let Some(in_context) = resp
        .in_context
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(in_context.to_string());
    }
    if let Some(note) = resp
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(note.to_string());
    }
    parts.join("\n\n")
}

impl AppState {
    fn define_can_side_chat(&self, region: &str) -> bool {
        if region
            .strip_prefix("artifact-passage-")
            .is_some_and(|id| !id.is_empty())
        {
            return true;
        }
        let Some(card) = self.selected_deck_card() else {
            return false;
        };
        (card.kind == DeckCardKind::Plan && card.decision_id.is_some())
            || (card.kind == DeckCardKind::Chat && self.active_standalone_chat().is_some())
    }

    fn build_define_request(
        &self,
        term: String,
        context_before: String,
        context_after: String,
        region: &str,
    ) -> DefineRequest {
        let card = self.selected_deck_card();
        let surface = infer_surface(region, card.as_ref().map(|c| c.kind));
        let artifact_id = region
            .strip_prefix("artifact-passage-")
            .filter(|id| !id.is_empty());

        let source_title = if let Some(id) = artifact_id {
            self.artifacts
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.title.clone())
                .filter(|t| !t.trim().is_empty())
        } else if let Some(open) = &self.features.inspector.open_file {
            Some(open.path.clone())
        } else if card.as_ref().is_some_and(|c| c.kind == DeckCardKind::Chat) {
            self.active_standalone_chat()
                .map(|c| c.title.clone())
                .filter(|t| !t.trim().is_empty())
        } else {
            card.as_ref()
                .map(|c| c.title.clone())
                .filter(|t| !t.trim().is_empty())
        };

        let section_heading = if let Some(id) = artifact_id {
            self.artifact_text(id)
                .and_then(|markdown| nearest_markdown_heading(markdown, &term))
        } else if let Some(decision_id) = card
            .as_ref()
            .filter(|c| c.kind == DeckCardKind::Plan)
            .and_then(|c| c.decision_id.as_deref())
        {
            self.decision_by_id(decision_id)
                .and_then(|decision| self.plan_artifact(decision_id, &decision.task_id))
                .and_then(|artifact| self.artifact_text(&artifact.id))
                .and_then(|markdown| nearest_markdown_heading(markdown, &term))
        } else {
            None
        };

        let task_id = self
            .inspector_task_id
            .as_deref()
            .or_else(|| card.as_ref().map(|c| c.task_id.as_str()))
            .or(self.selected_task_id.as_deref());
        let task_goal = task_id
            .and_then(|id| self.task_by_id(id))
            .and_then(|task| {
                let goal = task.goal.trim();
                if !goal.is_empty() {
                    Some(goal.to_string())
                } else {
                    let title = task.title.trim();
                    (!title.is_empty()).then(|| title.to_string())
                }
            });

        DefineRequest {
            term,
            context_before,
            context_after,
            surface,
            source_title,
            section_heading,
            task_goal,
        }
    }

    pub(crate) fn apply_define(&mut self, action: DefineAction) -> Option<BackendEffect> {
        match action {
            DefineAction::Open {
                term,
                context_before,
                context_after,
                region,
                bounds,
            } => {
                let term = term.trim().to_string();
                if term.is_empty() {
                    return None;
                }
                self.features.define.next_request_id += 1;
                let request_id = self.features.define.next_request_id;
                let can_side_chat = self.define_can_side_chat(&region);
                let demo = self.connection.is_demo();
                let status = if demo {
                    DefineStatus::Ready(DefineResponse {
                        term: term.clone(),
                        summary: format!(
                            "\"{term}\" in this context refers to the highlighted concept in the current Roger view."
                        ),
                        in_context: Some(
                            "Demo mode definition — live Roger calls your configured Define model slot."
                                .to_string(),
                        ),
                        note: None,
                        agent: "agy".to_string(),
                        model: "gemini-helium-high".to_string(),
                        cached: false,
                    })
                } else {
                    DefineStatus::Loading
                };
                self.features.define.active = Some(ActiveDefine {
                    request_id,
                    term: term.clone(),
                    context_before: context_before.clone(),
                    context_after: context_after.clone(),
                    region: region.clone(),
                    bounds,
                    status,
                    can_side_chat,
                });
                if demo {
                    return None;
                }
                let body = self.build_define_request(term, context_before, context_after, &region);
                self.request(ApiCommand::Task(TaskCommand::Define { body }))
            }
            DefineAction::Retry => {
                let active = self.features.define.active.clone()?;
                self.apply_define(DefineAction::Open {
                    term: active.term,
                    context_before: active.context_before,
                    context_after: active.context_after,
                    region: active.region,
                    bounds: active.bounds,
                })
            }
            DefineAction::Close => {
                self.features.define.active = None;
                None
            }
            DefineAction::Copy => {
                let text = match self.features.define.active.as_ref().map(|a| &a.status) {
                    Some(DefineStatus::Ready(resp)) => format_definition_copy(resp),
                    _ => return None,
                };
                if text.is_empty() {
                    return None;
                }
                self.set_info_toast("Copied definition");
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            DefineAction::Escalate => {
                let active = self.features.define.active.take()?;
                if let Some(artifact_id) = active
                    .region
                    .strip_prefix("artifact-passage-")
                    .filter(|id| !id.is_empty())
                {
                    return self.apply_feature(FeatureAction::Artifacts(
                        ArtifactsAction::Document(DocumentAction::DiscussPassage {
                            artifact_id: artifact_id.to_string(),
                            text: active.term,
                            heading: None,
                        }),
                    ));
                }
                if let Some(decision_id) = self
                    .selected_deck_card()
                    .filter(|c| c.kind == DeckCardKind::Plan)
                    .and_then(|c| c.decision_id)
                {
                    return self.apply_feature(FeatureAction::Chats(
                        ChatsAction::SideChatOnPassage {
                            decision_id,
                            text: active.term,
                        },
                    ));
                }
                if self
                    .selected_deck_card()
                    .is_some_and(|c| c.kind == DeckCardKind::Chat)
                {
                    if let Some(chat_id) = self.active_standalone_chat().map(|c| c.id.clone()) {
                        return self.apply_feature(FeatureAction::Chats(
                            ChatsAction::SideChatFromChat {
                                chat_id,
                                text: active.term,
                            },
                        ));
                    }
                }
                self.apply_feature(FeatureAction::Chats(ChatsAction::Quote {
                    field: "launcher-input".to_string(),
                    text: active.term,
                    at: None,
                    region: Some(active.region),
                }))
            }
        }
    }

    pub(crate) fn apply_define_reply(&mut self, request_term: &str, response: DefineResponse) {
        let Some(active) = self.features.define.active.as_mut() else {
            return;
        };
        if active.status != DefineStatus::Loading {
            return;
        }
        if active.term.eq_ignore_ascii_case(&response.term)
            || active.term.eq_ignore_ascii_case(request_term)
        {
            active.status = DefineStatus::Ready(response);
        }
    }

    pub(crate) fn apply_define_failure(&mut self, request_term: &str, error: &str) {
        let Some(active) = self.features.define.active.as_mut() else {
            return;
        };
        if active.status == DefineStatus::Loading && active.term.eq_ignore_ascii_case(request_term)
        {
            active.status = DefineStatus::Failed(error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ApiError;
    use crate::demo::build_demo_state;
    use crate::ConnectionStatus;
    use roger_core::UiAction;
    use roger_protocol::{ApiResponse, TaskReply};

    #[test]
    fn define_demo_open_copy_and_close() {
        let mut state = build_demo_state();
        let effect = state.apply_action(UiAction::Feature(Box::new(FeatureAction::Define(
            DefineAction::Open {
                term: "  idempotent  ".to_string(),
                context_before: "retries must be ".to_string(),
                context_after: " across restarts".to_string(),
                region: "artifact-passage-oart_spec_fruit_5".to_string(),
                bounds: Rect::new(10.0, 20.0, 80.0, 18.0),
            },
        ))));
        assert!(effect.is_none());
        let active = state.features.define.active.as_ref().expect("active define");
        assert_eq!(active.term, "idempotent");
        assert!(active.can_side_chat);
        assert!(matches!(active.status, DefineStatus::Ready(_)));

        let copy = state.apply_action(UiAction::Feature(Box::new(FeatureAction::Define(
            DefineAction::Copy,
        ))));
        assert!(matches!(
            copy,
            Some(BackendEffect::Native(NativeAction::CopyText(ref text))) if text.contains("idempotent")
        ));

        state.apply_action(UiAction::Feature(Box::new(FeatureAction::Define(
            DefineAction::Close,
        ))));
        assert!(state.features.define.active.is_none());
    }

    #[test]
    fn define_live_request_reply_failure_and_retry() {
        let mut state = AppState {
            connection: ConnectionStatus::Connected,
            ..AppState::default()
        };
        let effect = state.apply_action(UiAction::Feature(Box::new(FeatureAction::Define(
            DefineAction::Open {
                term: "backpressure".to_string(),
                context_before: "bounded channel applies ".to_string(),
                context_after: " to producers".to_string(),
                region: "card-passage:c1".to_string(),
                bounds: Rect::new(0.0, 0.0, 50.0, 16.0),
            },
        ))));
        let Some(BackendEffect::Api(cmd)) = effect else {
            panic!("expected api command");
        };
        assert!(matches!(
            state.features.define.active.as_ref().map(|a| &a.status),
            Some(DefineStatus::Loading)
        ));

        state.apply_failure(&cmd, &ApiError::local("timed out"));
        assert!(matches!(
            state.features.define.active.as_ref().map(|a| &a.status),
            Some(DefineStatus::Failed(msg)) if msg == "timed out"
        ));

        let retry = state.apply_action(UiAction::Feature(Box::new(FeatureAction::Define(
            DefineAction::Retry,
        ))));
        let Some(BackendEffect::Api(retry_cmd)) = retry else {
            panic!("expected retry api command");
        };
        state.apply_response(
            &retry_cmd,
            ApiResponse::Task(TaskReply::Define(Box::new(DefineResponse {
                term: "backpressure".to_string(),
                summary: "Flow control that slows producers when consumers lag.".to_string(),
                in_context: None,
                note: None,
                agent: "agy".to_string(),
                model: "gemini-helium-high".to_string(),
                cached: false,
            }))),
        );
        assert!(matches!(
            state.features.define.active.as_ref().map(|a| &a.status),
            Some(DefineStatus::Ready(resp)) if resp.summary.contains("Flow control")
        ));
    }
}
