use crate::logic::plan::plan_card::{normalize_plan_heading, plan_questions};
use crate::logic::plan::plan_diff::{
    build_plan_change_payload, diff_plan_documents, find_plan_revision, PlanDiff, PlanDiffSection,
    PlanSectionStatus,
};
use crate::logic::plan::plan_sections::{
    find_display_section_by_heading, group_plan_display_sections, pick_default_plan_section_id,
    resolve_question_context_section, PlanContextSection, PlanDisplaySection,
};
use crate::logic::plan::plan_side_chats::{active_edit_count, active_side_chat_edits};
use crate::{AppState, BackendEffect};
use roger_core::CardsAction;
use roger_protocol::{
    ArtifactCommand, OrchDecisionQuestion, OrchPlanChangeSection, OrchPlanSideChat,
    SummarizePlanChangesBody,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq)]
pub struct PlanInlineOverlay {
    pub base_text: String,
    pub diff: PlanDiff,
    pub sections: Vec<PlanDisplaySection>,
    pub touched_sections: HashMap<String, Vec<String>>,
    pub touched_questions: HashMap<String, Vec<String>>,
}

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
    inline_overlay: Option<PlanInlineOverlay>,
    inline_fingerprint: u64,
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

    pub fn context_for_question(
        &self,
        question: &OrchDecisionQuestion,
    ) -> Option<PlanContextSection> {
        resolve_question_context_section(&self.sections, question)
    }

    pub fn inline_overlay(&self) -> Option<&PlanInlineOverlay> {
        self.inline_overlay.as_ref()
    }

    pub fn inline_section_diff(&self, section_id: &str) -> Option<&PlanDiffSection> {
        let overlay = self.inline_overlay.as_ref()?;
        if let Some(found) = overlay.diff.sections.iter().find(|s| s.id == section_id) {
            return Some(found);
        }
        let heading = self
            .sections
            .iter()
            .find(|s| s.id == section_id)
            .or_else(|| overlay.sections.iter().find(|s| s.id == section_id))
            .map(|s| s.heading.as_str())?;
        let target = normalize_plan_heading(heading);
        overlay.diff.sections.iter().find(|s| {
            s.heading == heading
                || (!target.is_empty() && normalize_plan_heading(&s.heading) == target)
        })
    }

    pub fn chat_ids_for_section(&self, section_id: &str) -> &[String] {
        self.inline_overlay
            .as_ref()
            .and_then(|overlay| overlay.touched_sections.get(section_id))
            .map_or(&[], Vec::as_slice)
    }

    pub fn chat_ids_for_question(&self, question_id: &str) -> &[String] {
        self.inline_overlay
            .as_ref()
            .and_then(|overlay| overlay.touched_questions.get(question_id))
            .map_or(&[], Vec::as_slice)
    }
}

fn push_unique(list: &mut Vec<String>, id: &str) {
    if !list.iter().any(|existing| existing == id) {
        list.push(id.to_string());
    }
}

fn live_inline_chats<'a>(
    chats: &'a [OrchPlanSideChat],
    decision_id: &str,
) -> Vec<&'a OrchPlanSideChat> {
    let mut live: Vec<&OrchPlanSideChat> = chats
        .iter()
        .filter(|chat| {
            chat.decision_id == decision_id
                && chat.status == "open"
                && chat.applied_live
                && active_edit_count(chat) > 0
                && chat
                    .base_spec_snapshot
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
        })
        .collect();
    live.sort_by(|a, b| {
        (a.position, a.created_at.as_str()).cmp(&(b.position, b.created_at.as_str()))
    });
    live
}

fn inline_overlay_fingerprint(chats: &[&OrchPlanSideChat]) -> u64 {
    let mut hasher = DefaultHasher::new();
    chats.len().hash(&mut hasher);
    for chat in chats {
        chat.id.hash(&mut hasher);
        chat.position.hash(&mut hasher);
        chat.question_id.hash(&mut hasher);
        chat.section_heading.hash(&mut hasher);
        chat.base_spec_snapshot.hash(&mut hasher);
        chat.edits.len().hash(&mut hasher);
        for edit in &chat.edits {
            edit.id.hash(&mut hasher);
            edit.undone.hash(&mut hasher);
            edit.spec_edits.len().hash(&mut hasher);
            for se in &edit.spec_edits {
                se.section_heading.hash(&mut hasher);
            }
            edit.question_updates.len().hash(&mut hasher);
            for qu in &edit.question_updates {
                qu.id.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

fn build_inline_overlay(
    chats: &[&OrchPlanSideChat],
    text: &str,
    title: &str,
) -> Option<PlanInlineOverlay> {
    let base_text = chats.first()?.base_spec_snapshot.as_ref()?.clone();
    let diff = diff_plan_documents(Some(&base_text), text, Some(title));
    let sections = group_plan_display_sections(&diff.sections);
    let mut touched_sections: HashMap<String, Vec<String>> = HashMap::new();
    let mut touched_questions: HashMap<String, Vec<String>> = HashMap::new();

    for chat in chats {
        let mut mapped_any_section = false;
        for edit in active_side_chat_edits(chat) {
            for spec_edit in &edit.spec_edits {
                if let Some(heading) = spec_edit
                    .section_heading
                    .as_deref()
                    .map(str::trim)
                    .filter(|h| !h.is_empty())
                {
                    if let Some(sec) = find_display_section_by_heading(&sections, heading) {
                        push_unique(touched_sections.entry(sec.id.clone()).or_default(), &chat.id);
                        mapped_any_section = true;
                    }
                } else {
                    let needle = spec_edit.after.trim();
                    if !needle.is_empty() {
                        if let Some(sec) = sections.iter().find(|s| {
                            s.status != PlanSectionStatus::Unchanged && s.body.contains(needle)
                        }) {
                            push_unique(
                                touched_sections.entry(sec.id.clone()).or_default(),
                                &chat.id,
                            );
                            mapped_any_section = true;
                        }
                    }
                }
            }
            for q_update in &edit.question_updates {
                if let Some(qid) = q_update
                    .id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_unique(
                        touched_questions.entry(qid.to_string()).or_default(),
                        &chat.id,
                    );
                }
            }
        }
        if !mapped_any_section {
            if let Some(heading) = chat
                .section_heading
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
            {
                if let Some(sec) = find_display_section_by_heading(&sections, heading) {
                    push_unique(touched_sections.entry(sec.id.clone()).or_default(), &chat.id);
                }
            }
        }
        if let Some(qid) = chat
            .question_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            push_unique(
                touched_questions.entry(qid.to_string()).or_default(),
                &chat.id,
            );
        }
    }

    Some(PlanInlineOverlay {
        base_text,
        diff,
        sections,
        touched_sections,
        touched_questions,
    })
}

fn anchored_decisions(
    sections: &[PlanDisplaySection],
    questions: &[OrchDecisionQuestion],
) -> HashMap<String, Vec<(usize, String)>> {
    let mut anchored: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (index, question) in questions.iter().enumerate() {
        if let Some(context) = resolve_question_context_section(sections, question) {
            anchored
                .entry(context.display_section_id)
                .or_default()
                .push((index, question.prompt.clone()));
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

    pub(crate) fn plan_reading_mut(&mut self, decision_id: &str) -> &mut PlanReading {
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

    pub(crate) fn refresh_plan_view_if_active(&mut self, decision_id: &str) {
        let matches_selected = self
            .selected_deck_card()
            .is_some_and(|card| card.decision_id.as_deref() == Some(decision_id));
        let matches_loaded = self.features.cards.plan_view.as_ref().is_some_and(|view| {
            self.decision_by_id(decision_id)
                .and_then(|dec| self.plan_artifact(&dec.id, &dec.task_id))
                .is_some_and(|art| art.id == view.artifact_id)
        });
        if matches_selected || matches_loaded {
            if let Some(decision) = self.decision_by_id(decision_id).cloned() {
                self.refresh_plan_view(&decision.id, &decision.task_id, &decision.title);
            }
        }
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
        let live_chats = live_inline_chats(&self.features.chats.plan_side_chats, decision_id);
        let inline_fingerprint = inline_overlay_fingerprint(&live_chats);
        let shown = self.features.cards.plan_view.as_ref();
        if shown.is_some_and(|view| {
            view.artifact_id == artifact.id
                && view.text == text
                && view.previous == previous
                && view.questions == questions
                && view.inline_fingerprint == inline_fingerprint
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
        let inline_overlay = build_inline_overlay(&live_chats, text, title);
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
            inline_overlay,
            inline_fingerprint,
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

    pub(crate) fn focus_plan_quote_section(
        &mut self,
        decision_id: &str,
        heading: Option<&str>,
        needle: &str,
    ) -> Option<String> {
        if let Some(decision) = self.decision_by_id(decision_id).cloned() {
            let title = decision.title.clone();
            self.refresh_plan_view(decision_id, &decision.task_id, &title);
        }
        let view = self.features.cards.plan_view.as_ref()?;
        let normalized_needle: String = needle
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let target = heading
            .and_then(|h| find_display_section_by_heading(&view.sections, h))
            .or_else(|| {
                if normalized_needle.is_empty() {
                    return None;
                }
                view.sections.iter().find(|section| {
                    if section.status == PlanSectionStatus::Removed {
                        return false;
                    }
                    let combined: String = format!("{}\n{}", section.heading, section.body)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase();
                    combined.contains(&normalized_needle)
                })
            })
            .map(|section| (section.id.clone(), section.status, section.heading.clone()));
        let (id, status, matched_heading) = target?;
        let reading = self.plan_reading_mut(decision_id);
        reading.summary_open = false;
        if status == PlanSectionStatus::Unchanged {
            reading.changes_only = Some(false);
        }
        reading.section = Some(id);
        reading.all_sections = false;
        Some(matched_heading)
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
