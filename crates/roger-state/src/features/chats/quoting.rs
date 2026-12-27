use crate::logic::plan::inline_quote::insert_inline_quote;
use crate::logic::plan::plan_replies::track_plan_quote;
use crate::logic::plan::plan_side_chats::derive_side_chat_tab_title;
use crate::{AppState, BackendEffect};
use roger_core::{TextInputTarget, UiAction, UiCommand};
use roger_protocol::{CreatePlanSideChatBody, PlanCommand};

const TAB_TITLE_MAX: usize = 28;
const HEADING_NEEDLE: usize = 24;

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
    ) -> Option<BackendEffect> {
        if field == "launcher-input" && self.inspector_task_id.is_some() {
            self.apply_action_inner(UiAction::CloseInspector);
        }
        let current = self.field_value(&field).to_string();
        let at = at.filter(|&(start, end)| {
            start <= end && current.is_char_boundary(start) && current.is_char_boundary(end)
        });
        let edit = insert_inline_quote(&current, passage, at.map(|(start, end)| start..end))?;
        if let Some(decision_id) = field.strip_prefix("note:") {
            if let Some(decision) = self.decision_by_id(decision_id).cloned() {
                if decision.kind == "plan" {
                    let heading = self
                        .plan_artifact(decision_id, &decision.task_id)
                        .and_then(|artifact| self.artifact_text(&artifact.id))
                        .and_then(|markdown| section_heading(markdown, passage));
                    track_plan_quote(
                        &mut self.draft_mut(decision_id).quotes,
                        passage,
                        heading.as_deref(),
                    );
                }
            }
        }
        if field.ends_with("-note-input") {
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
            },
        })
    }
}

#[cfg(test)]
#[path = "quoting_tests.rs"]
mod tests;

#[cfg(test)]
mod heading_tests {
    use super::section_heading;

    #[test]
    fn a_passage_is_filed_under_the_heading_above_it() {
        let plan =
            "# Plan\n\nIntro.\n\n## Basket\n\nA tick box above the totals.\n\n## Price\nFree.";
        let heading = |passage| section_heading(plan, passage);
        assert_eq!(heading("tick box above").as_deref(), Some("Basket"));
        assert_eq!(heading("Basket\n\nA tick").as_deref(), Some("Basket"));
        assert_eq!(heading("Free.").as_deref(), Some("Price"));
        assert_eq!(heading("not in the plan"), None);
    }
}
