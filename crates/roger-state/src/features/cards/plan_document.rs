use crate::logic::plan::plan_card::{anchor_questions_to_sections, plan_questions, PlanSection};
use crate::logic::plan::plan_diff::{build_plan_change_payload, diff_plan_documents};
use crate::logic::plan::plan_diff::{find_plan_revision, PlanSectionStatus};
use crate::logic::plan::plan_sections::{
    find_display_section_by_heading, group_plan_display_sections, pick_default_plan_section_id,
    PlanDisplaySection,
};
use crate::{AppState, BackendEffect};
use roger_core::CardsAction;
use roger_protocol::{
    ArtifactCommand, OrchDecisionQuestion, OrchPlanChangeSection, SummarizePlanChangesBody,
};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct PlanDocumentView {
    pub artifact_id: String,
    text: String,
    previous: Option<(String, String)>,
    pub version: usize,
    pub previous_version: Option<usize>,
    pub sections: Vec<PlanDisplaySection>,
    changes: Vec<OrchPlanChangeSection>,
    questions: Vec<OrchDecisionQuestion>,
    anchored: HashMap<String, Vec<(usize, String)>>,
    replying: Vec<String>,
}

impl PlanDocumentView {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn changed(&self) -> usize {
        self.changes.len()
    }

    pub fn decisions_in(&self, section_id: &str) -> &[(usize, String)] {
        self.anchored.get(section_id).map_or(&[], Vec::as_slice)
    }

    pub fn has_open_reply(&self, section_id: &str) -> bool {
        self.replying.iter().any(|id| id == section_id)
    }
}

fn anchored_decisions(
    sections: &[PlanDisplaySection],
    questions: &[OrchDecisionQuestion],
) -> HashMap<String, Vec<(usize, String)>> {
    let searched: Vec<PlanSection> = sections
        .iter()
        .map(|section| PlanSection {
            id: section.id.clone(),
            slug: section.slug.clone(),
            level: 2,
            heading: section.heading.clone(),
            body: section.body.clone(),
        })
        .collect();
    let asked: Vec<&OrchDecisionQuestion> = questions.iter().collect();
    let found = anchor_questions_to_sections(&searched, &asked);
    let mut anchored: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (index, question) in questions.iter().enumerate() {
        if let Some(section) = found.get(&question.id) {
            let asked_here = anchored.entry(section.to_string()).or_default();
            asked_here.push((index, question.prompt.clone()));
        }
    }
    anchored
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanReading {
    changes_only: Option<bool>,
    pub comparing: bool,
    pub summary_open: bool,
    section: Option<String>,
    pub all_sections: bool,
}

impl AppState {
    pub fn plan_reading(&self, decision_id: &str) -> PlanReading {
        self.features
            .cards
            .plan_reading
            .get(decision_id)
            .cloned()
            .unwrap_or_default()
    }

    fn plan_reading_mut(&mut self, decision_id: &str) -> &mut PlanReading {
        let reading = &mut self.features.cards.plan_reading;
        reading.entry(decision_id.to_string()).or_default()
    }

    pub fn plan_shows_changes_only(&self, decision_id: &str, view: &PlanDocumentView) -> bool {
        view.previous_version.is_some()
            && self
                .plan_reading(decision_id)
                .changes_only
                .unwrap_or(view.changed() > 0)
    }

    pub fn plan_visible_sections<'a>(
        &'a self,
        decision_id: &str,
        view: &'a PlanDocumentView,
    ) -> Vec<&'a PlanDisplaySection> {
        let changes_only = self.plan_shows_changes_only(decision_id, view);
        let comparing = self.plan_reading(decision_id).comparing;
        view.sections
            .iter()
            .filter(|section| !changes_only || section.status != PlanSectionStatus::Unchanged)
            .filter(|section| comparing || section.status != PlanSectionStatus::Removed)
            .collect()
    }

    pub fn plan_side_chat_section_id(
        &self,
        decision_id: &str,
        view: &PlanDocumentView,
    ) -> Option<String> {
        let chats = &self.features.chats;
        let shown = chats.active_plan_side_chat.get(decision_id)?;
        let chat = chats
            .plan_side_chats
            .iter()
            .find(|chat| chat.id == *shown)?;
        if let Some(heading) = chat
            .section_heading
            .as_deref()
            .map(str::trim)
            .filter(|heading| !heading.is_empty())
        {
            if let Some(section) = find_display_section_by_heading(&view.sections, heading) {
                return Some(section.id.clone());
            }
        }
        let snippet: String = chat
            .highlight_text
            .trim()
            .to_lowercase()
            .chars()
            .take(64)
            .collect();
        if !snippet.is_empty() {
            if let Some(section) = view.sections.iter().find(|section| {
                section.status != PlanSectionStatus::Removed
                    && format!("{}\n{}", section.heading, section.body)
                        .to_lowercase()
                        .contains(&snippet)
            }) {
                return Some(section.id.clone());
            }
        }
        None
    }

    pub(crate) fn jump_to_side_chat_section(&mut self, decision_id: &str) {
        let Some(view) = self.features.cards.plan_view.clone() else {
            return;
        };
        let Some(section_id) = self.plan_side_chat_section_id(decision_id, &view) else {
            return;
        };
        let status = view
            .sections
            .iter()
            .find(|section| section.id == section_id)
            .map(|section| section.status);
        let reading = self.plan_reading_mut(decision_id);
        reading.summary_open = false;
        if status == Some(PlanSectionStatus::Unchanged) {
            reading.changes_only = Some(false);
        }
        reading.section = Some(section_id);
        reading.all_sections = false;
    }

    pub fn plan_open_section(&self, decision_id: &str, view: &PlanDocumentView) -> Option<String> {
        let visible: Vec<PlanDisplaySection> = self
            .plan_visible_sections(decision_id, view)
            .into_iter()
            .cloned()
            .collect();
        let chosen = self.plan_reading(decision_id).section;
        chosen
            .filter(|id| visible.iter().any(|section| section.id == *id))
            .or_else(|| {
                self.plan_side_chat_section_id(decision_id, view)
                    .filter(|id| visible.iter().any(|section| section.id == *id))
            })
            .or_else(|| {
                let revised = view.previous_version.is_some();
                pick_default_plan_section_id(&visible, revised).map(str::to_string)
            })
    }

    pub(crate) fn refresh_plan_view(&mut self, decision_id: &str, task_id: &str, title: &str) {
        let Some(artifact) = self.plan_artifact(decision_id, task_id) else {
            self.features.cards.plan_view = None;
            return;
        };
        let Some(text) = self.artifact_text(&artifact.id) else {
            self.features.cards.plan_view = None;
            return;
        };
        let task_artifacts: Vec<_> = self
            .artifacts_for_task(task_id)
            .into_iter()
            .cloned()
            .collect();
        let revision = find_plan_revision(&task_artifacts, artifact, &self.decisions);
        let previous = revision.previous.and_then(|previous| {
            let text = previous.content.clone()?;
            Some((previous.id.clone(), text))
        });
        let questions: Vec<OrchDecisionQuestion> = self
            .decision_by_id(decision_id)
            .map(|decision| plan_questions(decision).into_iter().cloned().collect())
            .unwrap_or_default();
        let shown = self.features.cards.plan_view.as_ref();
        if shown.is_some_and(|view| {
            view.artifact_id == artifact.id
                && view.text == text
                && view.previous == previous
                && view.questions == questions
        }) {
            self.mark_replied_sections(decision_id);
            return;
        }
        let diff = diff_plan_documents(
            previous.as_ref().map(|(_, text)| text.as_str()),
            text,
            Some(title),
        );
        let sections = group_plan_display_sections(&diff.sections);
        let anchored = anchored_decisions(&sections, &questions);
        self.features.cards.plan_view = Some(PlanDocumentView {
            questions,
            anchored,
            replying: Vec::new(),
            artifact_id: artifact.id.clone(),
            text: text.to_string(),
            version: revision.version,
            previous_version: previous.as_ref().and(revision.previous_version),
            sections,
            changes: if previous.is_some() {
                build_plan_change_payload(&diff)
            } else {
                Vec::new()
            },
            previous,
        });
        self.mark_replied_sections(decision_id);
    }

    fn mark_replied_sections(&mut self, decision_id: &str) {
        let Some(view) = self.features.cards.plan_view.as_ref() else {
            return;
        };
        let replying = self
            .plan_replies_for(decision_id)
            .filter(|reply| reply.status == "open")
            .flat_map(|reply| &reply.quotes)
            .filter_map(|quote| quote.section_heading.as_deref())
            .filter_map(|heading| find_display_section_by_heading(&view.sections, heading))
            .map(|section| section.id.clone())
            .collect();
        if let Some(view) = self.features.cards.plan_view.as_mut() {
            view.replying = replying;
        }
    }

    pub(crate) fn view_in_plan(&mut self, decision_id: &str, heading: Option<&str>) {
        self.apply_cards(CardsAction::ShowSideChat {
            decision_id: decision_id.to_string(),
            chat_id: None,
        });
        let from_decision = self.decision_by_id(decision_id).is_some_and(|decision| {
            self.plan_has_stepper(decision)
                && matches!(
                    self.plan_stage(decision),
                    crate::decisions::PlanStage::Question { .. }
                )
        });
        self.features.cards.return_to_decision_step =
            from_decision.then(|| (decision_id.to_string(), self.plan_step));
        self.plan_step = 0;
        let view = self.features.cards.plan_view.as_ref();
        let target = view.zip(heading).and_then(|(view, heading)| {
            find_display_section_by_heading(&view.sections, heading)
                .map(|section| (section.id.clone(), section.status))
        });
        let reading = self.plan_reading_mut(decision_id);
        reading.summary_open = false;
        if let Some((id, status)) = target {
            if status == PlanSectionStatus::Unchanged {
                reading.changes_only = Some(false);
            }
            reading.section = Some(id);
            reading.all_sections = false;
        }
    }

    pub(crate) fn toggle_plan_changes(&mut self, decision_id: &str) {
        let Some(view) = self.features.cards.plan_view.clone() else {
            return;
        };
        let shown = self.plan_shows_changes_only(decision_id, &view);
        let reading = self.plan_reading_mut(decision_id);
        reading.changes_only = Some(reading.summary_open || !shown);
        reading.summary_open = false;
    }

    pub(crate) fn toggle_plan_compare(&mut self, decision_id: &str) {
        let reading = self.plan_reading_mut(decision_id);
        reading.comparing = reading.summary_open || !reading.comparing;
        reading.summary_open = false;
    }

    pub(crate) fn toggle_plan_summary(&mut self, decision_id: &str) -> Option<BackendEffect> {
        let reading = self.plan_reading_mut(decision_id);
        reading.summary_open = !reading.summary_open;
        if !reading.summary_open {
            return None;
        }
        self.load_plan_summary()
    }

    pub fn plan_summary_command(&self) -> Option<ArtifactCommand> {
        let view = self.features.cards.plan_view.as_ref()?;
        Some(ArtifactCommand::SummarizeChanges {
            artifact_id: view.artifact_id.clone(),
            body: SummarizePlanChangesBody {
                changes: view.changes.clone(),
                ..Default::default()
            },
        })
    }

    pub(crate) fn load_plan_summary(&mut self) -> Option<BackendEffect> {
        let command = self.plan_summary_command()?;
        let view = self.features.cards.plan_view.as_ref()?;
        let summaries = &self.features.artifacts.change_summaries;
        if summaries.contains_key(&view.artifact_id) {
            return None;
        }
        self.request(command)
    }

    pub(crate) fn select_plan_section(&mut self, decision_id: &str, section_id: String) {
        let reading = self.plan_reading_mut(decision_id);
        reading.section = Some(section_id);
        reading.all_sections = false;
    }

    pub(crate) fn toggle_plan_sections(&mut self, decision_id: &str) {
        let reading = self.plan_reading_mut(decision_id);
        reading.all_sections = !reading.all_sections;
    }
}

#[cfg(test)]
mod tests {
    use crate::client::ApiError;
    use crate::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::{CanvasMode, CardsAction, UiAction};
    use roger_protocol::{
        ApiCommand, OrchArtifact, OrchDecision, OrchDecisionQuestion, OrchPlanQuote, OrchPlanReply,
        OrchTask, OrchTaskStatus,
    };

    fn revised_plan() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        state.decisions = vec![OrchDecision {
            id: "odec_2".into(),
            task_id: "otask_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        let spec = |id: &str, decision: &str, at: &str, content: &str| OrchArtifact {
            id: id.into(),
            task_id: "otask_1".into(),
            decision_id: Some(decision.into()),
            kind: "spec".into(),
            content: Some(content.into()),
            created_at: at.into(),
            ..Default::default()
        };
        state.artifacts = vec![
            spec(
                "a2",
                "odec_2",
                "2026-02-01T00:00:00Z",
                "## Totals\nRound at the end.\n\n## Refunds\nRound them too.",
            ),
            spec(
                "a1",
                "odec_1",
                "2026-01-01T00:00:00Z",
                "## Totals\nRound at the end.",
            ),
        ];
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state
    }

    fn headings(state: &AppState) -> Vec<String> {
        let view = state.features.cards.plan_view.as_ref().unwrap();
        state
            .plan_visible_sections("odec_2", view)
            .iter()
            .map(|section| section.heading.clone())
            .collect()
    }

    #[test]
    fn a_revision_shows_what_changed_until_asked_for_the_whole_plan() {
        let mut state = revised_plan();
        let view = state.features.cards.plan_view.as_ref().unwrap();
        assert_eq!((view.previous_version, view.version), (Some(1), 2));
        assert_eq!(headings(&state), ["Refunds"]);
        state.apply_action(CardsAction::TogglePlanChanges("odec_2".into()).into());
        assert_eq!(headings(&state), ["Totals", "Refunds"]);
    }

    #[test]
    fn the_change_summary_is_asked_for_once_it_is_opened() {
        let mut state = revised_plan();
        state.take_effects();
        let open: UiAction = CardsAction::TogglePlanSummary("odec_2".into()).into();
        assert!(matches!(
            state.apply_action(open.clone()),
            Some(BackendEffect::Api(_))
        ));
        assert!(state.plan_reading("odec_2").summary_open);
        state.apply_action(open.clone());
        assert!(state.apply_action(open).is_none());
    }

    #[test]
    fn sections_show_their_decisions_and_replies_and_a_reply_leads_back() {
        let mut state = revised_plan();
        state.decisions[0].questions = vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "Which way do halves go?".into(),
            section_heading: Some("Refunds".into()),
            ..Default::default()
        }];
        state.upsert_plan_reply(OrchPlanReply {
            id: "r1".into(),
            decision_id: "odec_2".into(),
            kind: "reply".into(),
            status: "open".into(),
            quotes: vec![OrchPlanQuote {
                text: "Round at the end.".into(),
                section_heading: Some("Totals".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        let view = state.features.cards.plan_view.clone().expect("a plan");
        let [totals, refunds] = &view.sections[..] else {
            panic!("two sections");
        };
        assert_eq!(view.decisions_in(&refunds.id)[0].0, 0);
        assert!(view.decisions_in(&totals.id).is_empty());
        assert!(view.has_open_reply(&totals.id));
        assert!(!view.has_open_reply(&refunds.id));

        state.apply_action(UiAction::SetPlanStep(1));
        state.apply_action(
            CardsAction::ViewInPlan {
                decision_id: "odec_2".into(),
                heading: Some("Totals".into()),
            }
            .into(),
        );
        assert_eq!(state.plan_step, 0);
        assert_eq!(
            state.plan_open_section("odec_2", &view),
            Some(totals.id.clone())
        );
        assert!(!state.plan_shows_changes_only("odec_2", &view));
    }

    #[test]
    fn a_missing_summary_model_is_told_apart_from_other_failures() {
        let mut state = revised_plan();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        let command = ApiCommand::from(state.plan_summary_command().expect("changes"));
        let mut error = ApiError::local("No usable AI model is set up");
        error.data = serde_json::json!({ "code": "no_model" });
        state.apply_failure(&command, &error);
        assert!(state.features.cards.no_summary_model);
        assert_eq!(state.status_toast, None);

        state.apply_failure(&command, &ApiError::local("The model timed out"));
        assert!(!state.features.cards.no_summary_model);
    }
}
