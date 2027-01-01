use crate::logic::plan::plan_card::{normalize_plan_heading, plan_questions};
use crate::logic::plan::plan_diff::{
    build_plan_change_payload, diff_plan_documents, find_plan_revision, PlanDiff, PlanDiffSection,
    PlanSectionStatus,
};
use crate::logic::plan::plan_outline::{outline_plan_sections, PlanOutline};
use crate::logic::plan::plan_sections::{
    find_display_section_by_heading, group_plan_display_sections,
    resolve_question_context_section, PlanContextSection, PlanDisplaySection,
};
use crate::logic::plan::plan_side_chats::{active_edit_count, active_side_chat_edits};
use crate::{AppState, BackendEffect};
use roger_core::{CardsAction, InlinePlanViewMode};
use roger_protocol::{
    ArtifactCommand, OrchDecisionQuestion, OrchPlanChangeSection, OrchPlanEdit, OrchPlanSideChat,
    SummarizePlanChangesBody,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionInlineChange {
    pub chat_id: String,
    pub edit_id: String,
    pub summary: String,
    pub question_fields: Vec<String>,
    pub spec_edits: Vec<OrchPlanEdit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionInlineStatus {
    pub step_updated: bool,
    pub primary_chat_id: Option<String>,
    pub section_heading: Option<String>,
    pub changes: Vec<QuestionInlineChange>,
    pub other_plan_sections: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanInlineOverlay {
    pub base_text: String,
    pub diff: PlanDiff,
    pub sections: Vec<PlanDisplaySection>,
    pub touched_sections: HashMap<String, Vec<String>>,
    pub touched_questions: HashMap<String, Vec<String>>,
    pub question_statuses: HashMap<String, QuestionInlineStatus>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanDocumentView {
    pub artifact_id: String,
    text: String,
    previous: Option<(String, String)>,
    pub version: usize,
    pub previous_version: Option<usize>,
    pub sections: Vec<PlanDisplaySection>,
    pub outline: PlanOutline,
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

    pub fn question_inline_status(&self, question_id: &str) -> Option<&QuestionInlineStatus> {
        self.inline_overlay
            .as_ref()
            .and_then(|overlay| overlay.question_statuses.get(question_id))
    }

    pub fn inline_diff_for_context(&self, context: &PlanContextSection) -> Option<&PlanDiffSection> {
        let overlay = self.inline_overlay.as_ref()?;
        find_diff_section_for_context(&overlay.diff, context)
    }

    pub fn section_has_inline_diff(&self, section_id: &str) -> bool {
        let Some(overlay) = self.inline_overlay.as_ref() else {
            return false;
        };
        if self
            .inline_section_diff(section_id)
            .is_some_and(|d| d.status != PlanSectionStatus::Unchanged)
        {
            return true;
        }
        self.sections
            .iter()
            .find(|s| s.id == section_id)
            .is_some_and(|sec| {
                sec.child_section_ids.iter().any(|child_id| {
                    overlay
                        .diff
                        .sections
                        .iter()
                        .find(|d| d.id == *child_id)
                        .is_some_and(|d| d.status != PlanSectionStatus::Unchanged)
                })
            })
    }
}

fn push_unique(list: &mut Vec<String>, id: &str) {
    if !list.iter().any(|existing| existing == id) {
        list.push(id.to_string());
    }
}

fn headings_match(left: &str, right: &str) -> bool {
    let l = left.trim();
    let r = right.trim();
    if l.is_empty() || r.is_empty() {
        return false;
    }
    if l == r {
        return true;
    }
    let nl = normalize_plan_heading(l);
    let nr = normalize_plan_heading(r);
    !nl.is_empty() && nl == nr
}

fn find_diff_section_for_context<'a>(
    diff: &'a PlanDiff,
    context: &PlanContextSection,
) -> Option<&'a PlanDiffSection> {
    diff.sections
        .iter()
        .find(|s| s.id == context.id)
        .or_else(|| {
            diff.sections
                .iter()
                .find(|s| headings_match(&s.heading, &context.heading))
        })
        .filter(|s| s.status != PlanSectionStatus::Unchanged)
}

fn spec_edit_matches_context(
    spec_edit: &OrchPlanEdit,
    context: &PlanContextSection,
    context_diff: Option<&PlanDiffSection>,
    sections: &[PlanDisplaySection],
) -> bool {
    if let Some(heading) = spec_edit
        .section_heading
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        if headings_match(heading, &context.heading) {
            return true;
        }
        if context.id == context.display_section_id {
            if let Some(sec) = sections.iter().find(|s| s.id == context.display_section_id) {
                if sec
                    .child_headings
                    .iter()
                    .any(|child| headings_match(heading, child))
                {
                    return true;
                }
            }
        }
    }
    if let Some(diff_sec) = context_diff {
        let after = spec_edit.after.trim();
        if !after.is_empty() && diff_sec.body.contains(after) {
            return true;
        }
        let before = spec_edit.before.trim();
        if !before.is_empty()
            && diff_sec
                .previous_body
                .as_deref()
                .is_some_and(|prev| prev.contains(before))
        {
            return true;
        }
    }
    false
}

fn resolve_spec_edit_heading(spec_edit: &OrchPlanEdit, diff: &PlanDiff) -> Option<String> {
    if let Some(heading) = spec_edit
        .section_heading
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        if let Some(sec) = diff
            .sections
            .iter()
            .find(|s| headings_match(&s.heading, heading))
        {
            return Some(sec.heading.clone());
        }
        return Some(heading.to_string());
    }
    let after = spec_edit.after.trim();
    if !after.is_empty() {
        if let Some(sec) = diff
            .sections
            .iter()
            .find(|s| s.status != PlanSectionStatus::Unchanged && s.body.contains(after))
        {
            if !sec.heading.trim().is_empty() {
                return Some(sec.heading.clone());
            }
        }
    }
    let before = spec_edit.before.trim();
    if !before.is_empty() {
        if let Some(sec) = diff.sections.iter().find(|s| {
            s.status != PlanSectionStatus::Unchanged
                && s.previous_body
                    .as_deref()
                    .is_some_and(|prev| prev.contains(before))
        }) {
            if !sec.heading.trim().is_empty() {
                return Some(sec.heading.clone());
            }
        }
    }
    None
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
            edit.summary.hash(&mut hasher);
            edit.spec_edits.len().hash(&mut hasher);
            for se in &edit.spec_edits {
                se.section_heading.hash(&mut hasher);
                se.before.hash(&mut hasher);
                se.after.hash(&mut hasher);
            }
            edit.question_updates.len().hash(&mut hasher);
            for qu in &edit.question_updates {
                qu.id.hash(&mut hasher);
                qu.prompt.is_some().hash(&mut hasher);
                qu.options.is_some().hash(&mut hasher);
                qu.section_heading.hash(&mut hasher);
                qu.allow_custom.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

fn build_inline_overlay(
    chats: &[&OrchPlanSideChat],
    questions: &[OrchDecisionQuestion],
    text: &str,
    title: &str,
) -> Option<PlanInlineOverlay> {
    let base_text = chats.first()?.base_spec_snapshot.as_ref()?.clone();
    let diff = diff_plan_documents(Some(&base_text), text, Some(title));
    let sections = group_plan_display_sections(&diff.sections);
    let mut touched_sections: HashMap<String, Vec<String>> = HashMap::new();
    let mut touched_questions: HashMap<String, Vec<String>> = HashMap::new();
    let mut question_statuses: HashMap<String, QuestionInlineStatus> = HashMap::new();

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
    }

    for question in questions {
        let context = resolve_question_context_section(&sections, question);
        let context_diff = context
            .as_ref()
            .and_then(|ctx| find_diff_section_for_context(&diff, ctx));
        let context_changed = context_diff.is_some()
            || context.as_ref().is_some_and(|ctx| {
                ctx.id == ctx.display_section_id
                    && sections
                        .iter()
                        .find(|s| s.id == ctx.display_section_id)
                        .is_some_and(|s| s.status != PlanSectionStatus::Unchanged)
            });

        let mut changes = Vec::new();
        let mut other_plan_sections = Vec::new();
        let mut primary_chat_id: Option<String> = None;

        for chat in chats {
            let from_this_question_chat = chat
                .question_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|qid| qid == question.id);

            for edit in active_side_chat_edits(chat) {
                let mut question_fields = Vec::new();
                for q_update in &edit.question_updates {
                    if q_update
                        .id
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|qid| qid == question.id)
                    {
                        if q_update.prompt.is_some() {
                            push_unique(&mut question_fields, "Prompt");
                        }
                        if q_update.options.is_some() {
                            push_unique(&mut question_fields, "Options");
                        }
                        if q_update.section_heading.is_some() {
                            push_unique(&mut question_fields, "Section");
                        }
                        if q_update.allow_custom.is_some() {
                            push_unique(&mut question_fields, "Custom answer");
                        }
                        if question_fields.is_empty() {
                            push_unique(&mut question_fields, "Decision");
                        }
                    }
                }

                let mut matched_spec_edits = Vec::new();
                if context_changed {
                    if let Some(ctx) = context.as_ref() {
                        for spec_edit in &edit.spec_edits {
                            if spec_edit_matches_context(spec_edit, ctx, context_diff, &sections) {
                                matched_spec_edits.push(spec_edit.clone());
                            }
                        }
                    }
                }

                if !question_fields.is_empty() || !matched_spec_edits.is_empty() {
                    push_unique(
                        touched_questions.entry(question.id.clone()).or_default(),
                        &chat.id,
                    );
                    if primary_chat_id.is_none() {
                        primary_chat_id = Some(chat.id.clone());
                    }
                    changes.push(QuestionInlineChange {
                        chat_id: chat.id.clone(),
                        edit_id: edit.id.clone(),
                        summary: edit.summary.clone(),
                        question_fields,
                        spec_edits: matched_spec_edits,
                    });
                } else if from_this_question_chat {
                    let mut found_other = false;
                    for spec_edit in &edit.spec_edits {
                        if let Some(heading) = resolve_spec_edit_heading(spec_edit, &diff) {
                            push_unique(&mut other_plan_sections, &heading);
                            found_other = true;
                        }
                    }
                    if !found_other {
                        if let Some(heading) = chat
                            .section_heading
                            .as_deref()
                            .map(str::trim)
                            .filter(|h| !h.is_empty())
                        {
                            if context
                                .as_ref()
                                .is_none_or(|ctx| !headings_match(heading, &ctx.heading))
                            {
                                push_unique(&mut other_plan_sections, heading);
                                found_other = true;
                            }
                        }
                    }
                    if !found_other {
                        for sec in &diff.sections {
                            if sec.status != PlanSectionStatus::Unchanged
                                && !sec.heading.trim().is_empty()
                            {
                                push_unique(&mut other_plan_sections, &sec.heading);
                            }
                        }
                    }
                    if primary_chat_id.is_none() {
                        primary_chat_id = Some(chat.id.clone());
                    }
                }
            }
        }

        let step_updated = !changes.is_empty() || context_changed;
        if step_updated && primary_chat_id.is_none() {
            if let Some(ctx) = context.as_ref() {
                if let Some(chat_id) = touched_sections
                    .get(&ctx.display_section_id)
                    .and_then(|ids| ids.first())
                {
                    primary_chat_id = Some(chat_id.clone());
                    push_unique(
                        touched_questions.entry(question.id.clone()).or_default(),
                        chat_id,
                    );
                } else if let Some(first_chat) = chats.first() {
                    primary_chat_id = Some(first_chat.id.clone());
                    push_unique(
                        touched_questions.entry(question.id.clone()).or_default(),
                        &first_chat.id,
                    );
                }
            }
        }

        if step_updated || !other_plan_sections.is_empty() {
            let section_heading = context_changed
                .then(|| context.as_ref().map(|ctx| ctx.heading.clone()))
                .flatten()
                .or_else(|| {
                    changes.iter().find_map(|c| {
                        c.spec_edits
                            .iter()
                            .find_map(|se| se.section_heading.clone())
                    })
                });
            question_statuses.insert(
                question.id.clone(),
                QuestionInlineStatus {
                    step_updated,
                    primary_chat_id,
                    section_heading,
                    changes,
                    other_plan_sections,
                },
            );
        }
    }

    Some(PlanInlineOverlay {
        base_text,
        diff,
        sections,
        touched_sections,
        touched_questions,
        question_statuses,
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
    pub overview_open: bool,
    expanded: HashMap<String, bool>,
    focus: Option<String>,
}

impl PlanReading {
    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    fn jump_to(&mut self, section_id: String) {
        self.expanded.insert(section_id.clone(), true);
        self.focus = Some(section_id);
    }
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

    pub fn plan_detail_sections<'a>(
        &'a self,
        decision_id: &str,
        view: &'a PlanDocumentView,
    ) -> Vec<&'a PlanDisplaySection> {
        let changes_only = self.plan_shows_changes_only(decision_id, view);
        let reading = self.plan_reading(decision_id);
        let side_chat = self.plan_side_chat_section_id(decision_id, view);
        let overview = view.outline.overview.iter().filter(|section| {
            reading.comparing
                || reading.focus.as_ref() == Some(&section.id)
                || side_chat.as_ref() == Some(&section.id)
        });
        overview
            .chain(&view.outline.details)
            .filter(|section| !changes_only || section.status != PlanSectionStatus::Unchanged)
            .filter(|section| reading.comparing || section.status != PlanSectionStatus::Removed)
            .collect()
    }

    pub fn plan_overview_sections<'a>(
        &'a self,
        decision_id: &str,
        view: &'a PlanDocumentView,
    ) -> Vec<&'a PlanDisplaySection> {
        let shown = self.plan_detail_sections(decision_id, view);
        view.outline
            .overview
            .iter()
            .filter(|section| !shown.iter().any(|other| other.id == section.id))
            .filter(|section| section.status != PlanSectionStatus::Removed)
            .collect()
    }

    pub fn plan_section_expanded(
        &self,
        decision_id: &str,
        view: &PlanDocumentView,
        section: &PlanDisplaySection,
    ) -> bool {
        let reading = self.plan_reading(decision_id);
        reading
            .expanded
            .get(&section.id)
            .copied()
            .unwrap_or_else(|| {
                view.outline.is_single_section()
                    || (reading.comparing && section.status != PlanSectionStatus::Unchanged)
                    || self.plan_side_chat_section_id(decision_id, view).as_ref()
                        == Some(&section.id)
            })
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
        reading.jump_to(section_id);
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
        let outline = outline_plan_sections(&diff.sections);
        let anchored = anchored_decisions(&sections, &questions);
        let inline_overlay = build_inline_overlay(&live_chats, &questions, text, title);
        self.features.cards.plan_view = Some(PlanDocumentView {
            questions,
            anchored,
            replying: Vec::new(),
            artifact_id: artifact.id.clone(),
            text: text.to_string(),
            version: revision.version,
            previous_version: previous.as_ref().and(revision.previous_version),
            sections,
            outline,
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
            let pinned = view.outline.pinned_by_heading(heading);
            let section =
                pinned.or_else(|| find_display_section_by_heading(&view.sections, heading));
            section.map(|section| {
                (
                    section.id.clone(),
                    section.status,
                    view.section_has_inline_diff(&section.id),
                )
            })
        });
        let reading = self.plan_reading_mut(decision_id);
        reading.summary_open = false;
        if let Some((id, status, has_inline_diff)) = target {
            if status == PlanSectionStatus::Unchanged {
                reading.changes_only = Some(false);
            }
            reading.jump_to(id);
            if has_inline_diff {
                self.features
                    .cards
                    .inline_plan_view
                    .insert(decision_id.to_string(), InlinePlanViewMode::Diff);
            }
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
        reading.jump_to(id);
        Some(matched_heading)
    }

    pub(crate) fn toggle_plan_section(&mut self, decision_id: &str, section_id: String) {
        let Some(view) = self.features.cards.plan_view.as_ref() else {
            return;
        };
        let expanded = self
            .plan_detail_sections(decision_id, view)
            .into_iter()
            .find(|section| section.id == section_id)
            .is_some_and(|section| self.plan_section_expanded(decision_id, view, section));
        let reading = self.plan_reading_mut(decision_id);
        reading.expanded.insert(section_id, !expanded);
    }

    pub fn plan_all_expanded(&self, decision_id: &str, view: &PlanDocumentView) -> bool {
        self.plan_detail_sections(decision_id, view)
            .into_iter()
            .all(|section| self.plan_section_expanded(decision_id, view, section))
    }

    pub(crate) fn toggle_plan_sections(&mut self, decision_id: &str) {
        let Some(view) = self.features.cards.plan_view.as_ref() else {
            return;
        };
        let expand = !self.plan_all_expanded(decision_id, view);
        let mut reading = self.plan_reading(decision_id);
        for section in self.plan_detail_sections(decision_id, view) {
            reading.expanded.insert(section.id.clone(), expand);
        }
        *self.plan_reading_mut(decision_id) = reading;
    }
}
