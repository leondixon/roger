use crate::clock::iso;
use crate::decisions::PlanStage;
use crate::logic::plan::plan_card::{is_question_step_valid, plan_questions};
use crate::logic::plan::plan_diff::PlanSectionStatus;
use crate::logic::threads::age::format_relative_time;
use crate::logic::threads::status_ref_text::strip_status_refs;
use crate::logic::threads::subthreads::short_subthread_names;
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind};
use roger_core::{CanvasMode, ViewMode};
use roger_protocol::{
    CatchUpPoint, CatchUpSource, OrchTaskStatus, TaskCommand, ThreadCatchUp, ThreadCatchUpRequest,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const CATCH_UP_THRESHOLD_MS: i64 = 3_600_000;
pub const SEEN_DWELL_MS: i64 = 5_000;
pub const USER_ACTIVE_WINDOW_MS: i64 = 60_000;
pub const SLEEP_GAP_MS: i64 = 30_000;
pub const CATCH_UP_TIMEOUT_MS: i64 = 20_000;
const SEEN_REFRESH_INTERVAL_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatchUpNeedTone {
    Success,
    Warning,
    Accent,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchUpNeed {
    pub text: String,
    pub tone: CatchUpNeedTone,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CardCatchUpEntry {
    pub open: bool,
    pub loading: bool,
    pub since_ms: Option<i64>,
    pub updated_since: bool,
    pub content: Option<ThreadCatchUp>,
    pub requested_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatchUpState {
    pub entries: HashMap<String, CardCatchUpEntry>,
    #[serde(skip)]
    pub last_activity_ms: Option<i64>,
    #[serde(skip)]
    pub front_task_id: Option<String>,
    #[serde(skip)]
    pub front_dwell_ms: i64,
    #[serde(skip)]
    pub front_seen_recorded: bool,
    #[serde(skip)]
    pub last_seen_touch_ms: Option<i64>,
    #[serde(skip)]
    pub dismissed_this_visit: HashSet<String>,
}

pub fn card_supports_catch_up(kind: DeckCardKind) -> bool {
    matches!(
        kind,
        DeckCardKind::Plan
            | DeckCardKind::Decision
            | DeckCardKind::Results
            | DeckCardKind::Review
            | DeckCardKind::Audit
    )
}

fn compact_line(raw: &str, max_chars: usize) -> String {
    let stripped = strip_status_refs(raw);
    let collapsed = stripped
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.trim_start_matches(['#', '-', '*', '>', ' ']).trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let clean = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max_chars {
        return clean;
    }
    let slice: String = clean.chars().take(max_chars).collect();
    if let Some(pos) = slice.rfind(['.', '!', '?']) {
        if pos >= max_chars / 2 {
            return slice[..=pos].trim().to_string();
        }
    }
    if let Some(pos) = slice.rfind(' ') {
        if pos >= max_chars / 2 {
            return format!(
                "{}…",
                slice[..pos].trim_end_matches([',', ';', ':', '-', ' '])
            );
        }
    }
    format!("{slice}…")
}

fn question_short_name(question: &roger_protocol::OrchDecisionQuestion) -> String {
    if let Some(heading) = question
        .section_heading
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        return compact_line(heading, 42);
    }
    compact_line(&question.prompt, 48)
}

impl AppState {
    pub fn front_catch_up_card(&self) -> Option<DeckCard> {
        if self.view_mode != ViewMode::Main
            || self.canvas_mode != CanvasMode::Cards
            || self.inspector_open()
            || self.settings_open
            || self.setup_open
        {
            return None;
        }
        let card = self.selected_deck_card()?;
        card_supports_catch_up(card.kind).then_some(card)
    }

    pub fn card_catch_up(&self, task_id: &str) -> Option<&CardCatchUpEntry> {
        self.features.cards.catch_up.entries.get(task_id)
    }

    pub fn catch_up_last_seen_label(&self, entry: &CardCatchUpEntry) -> Option<String> {
        let since_ms = entry.since_ms?;
        if self.now_ms <= 0 {
            return None;
        }
        let rel = format_relative_time(&iso(since_ms), self.now_ms, self.utc_offset_minutes);
        (!rel.is_empty()).then(|| format!("Last seen {rel}"))
    }

    pub fn compute_catch_up_needs(&self, card: &DeckCard) -> CatchUpNeed {
        match card.kind {
            DeckCardKind::Plan => self.plan_catch_up_need(card),
            DeckCardKind::Decision => self.decision_catch_up_need(card),
            DeckCardKind::Results => self.results_catch_up_need(card),
            DeckCardKind::Review | DeckCardKind::Audit => self.review_catch_up_need(card),
            _ => CatchUpNeed {
                text: "Waiting for your review".to_string(),
                tone: CatchUpNeedTone::Accent,
            },
        }
    }

    fn plan_catch_up_need(&self, card: &DeckCard) -> CatchUpNeed {
        let decision = card
            .decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id));
        let Some(decision) = decision else {
            return CatchUpNeed {
                text: "Ready to approve".to_string(),
                tone: CatchUpNeedTone::Success,
            };
        };
        let questions = plan_questions(decision);
        if questions.is_empty() || self.plan_stage(decision) == PlanStage::Approve {
            return CatchUpNeed {
                text: "Ready to approve".to_string(),
                tone: CatchUpNeedTone::Success,
            };
        }
        let draft = self.decision_draft(&decision.id);
        let open_names: Vec<String> = questions
            .iter()
            .filter(|q| {
                let explicit = draft.and_then(|d| d.answers.get(&q.id));
                match explicit {
                    None => true,
                    Some(answer) => {
                        let files = self.question_attachments(&decision.id, &q.id);
                        !is_question_step_valid(q, Some(answer), &files)
                    }
                }
            })
            .map(|q| question_short_name(q))
            .collect();
        if open_names.is_empty() {
            return CatchUpNeed {
                text: "Ready to approve".to_string(),
                tone: CatchUpNeedTone::Success,
            };
        }
        let text = match open_names.as_slice() {
            [one] => format!("Open decision: {one}"),
            [one, two] => format!("Open decisions: {one}, {two}"),
            [one, two, three] => format!("Open decisions: {one}, {two}, {three}"),
            many => format!(
                "Open decisions: {}, {} (+{} more)",
                many[0],
                many[1],
                many.len() - 2
            ),
        };
        CatchUpNeed {
            text,
            tone: CatchUpNeedTone::Warning,
        }
    }

    fn decision_catch_up_need(&self, card: &DeckCard) -> CatchUpNeed {
        let decision = card
            .decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id));
        let prompt = decision
            .and_then(|d| {
                let q = d
                    .questions
                    .first()
                    .map(|q| q.prompt.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!d.question.trim().is_empty()).then_some(d.question.as_str()))
                    .or_else(|| (!d.title.trim().is_empty()).then_some(d.title.as_str()));
                q.map(|s| compact_line(s, 72))
            })
            .filter(|s| !s.is_empty());
        let text = match prompt {
            Some(prompt) => format!("Needs your decision: {prompt}"),
            None => "Needs your decision".to_string(),
        };
        CatchUpNeed {
            text,
            tone: CatchUpNeedTone::Warning,
        }
    }

    fn results_catch_up_need(&self, card: &DeckCard) -> CatchUpNeed {
        let task = self.task_by_id(&card.task_id);
        if task.is_some_and(|t| t.status == OrchTaskStatus::Running) {
            return CatchUpNeed {
                text: "Waiting for results to finish".to_string(),
                tone: CatchUpNeedTone::Accent,
            };
        }
        let decision = card
            .decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id));
        if let Some(decision) = decision {
            let subs = self.result_subthreads(&card.task_id);
            let names = short_subthread_names(&subs);
            let picked = self.picked_results(decision);
            if !picked.is_empty() {
                let picked_names: Vec<&str> = picked
                    .iter()
                    .filter_map(|sub| {
                        subs.iter()
                            .position(|s| s.id == sub.id)
                            .and_then(|at| names.get(at).copied())
                    })
                    .collect();
                let label = if picked_names.is_empty() {
                    "Ready to continue".to_string()
                } else {
                    format!("Ready to continue with {}", picked_names.join(", "))
                };
                return CatchUpNeed {
                    text: label,
                    tone: CatchUpNeedTone::Success,
                };
            }
            if subs.len() >= 2 {
                return CatchUpNeed {
                    text: format!("Compare {} results and pick one to continue", subs.len()),
                    tone: CatchUpNeedTone::Warning,
                };
            }
        }
        CatchUpNeed {
            text: "Pick a result to continue".to_string(),
            tone: CatchUpNeedTone::Warning,
        }
    }

    fn review_catch_up_need(&self, card: &DeckCard) -> CatchUpNeed {
        let Some(task) = self.task_by_id(&card.task_id) else {
            return CatchUpNeed {
                text: "Ready to review".to_string(),
                tone: CatchUpNeedTone::Accent,
            };
        };
        let facts = self.review_facts(task);
        if facts.push_failed {
            return CatchUpNeed {
                text: "Push failed — retry push or inspect".to_string(),
                tone: CatchUpNeedTone::Danger,
            };
        }
        if task.merge_blocker.is_some() {
            return CatchUpNeed {
                text: "Merge blocked — resolve conflicts to ship".to_string(),
                tone: CatchUpNeedTone::Warning,
            };
        }
        if task.status == OrchTaskStatus::Testing {
            return CatchUpNeed {
                text: "Checks running — review changes".to_string(),
                tone: CatchUpNeedTone::Accent,
            };
        }
        if facts.read_only {
            let text = if task.suggested_actions.is_empty() {
                "Ready to review findings".to_string()
            } else {
                "Review findings or start a follow-up".to_string()
            };
            return CatchUpNeed {
                text,
                tone: CatchUpNeedTone::Success,
            };
        }
        if facts.no_diff {
            return CatchUpNeed {
                text: "Ready to review and accept".to_string(),
                tone: CatchUpNeedTone::Success,
            };
        }
        CatchUpNeed {
            text: "Ready to review and ship".to_string(),
            tone: CatchUpNeedTone::Success,
        }
    }

    pub fn build_local_catch_up_facts(
        &self,
        task_id: &str,
        since_ms: Option<i64>,
    ) -> ThreadCatchUp {
        let task = self.task_by_id(task_id);
        let purpose = task
            .and_then(|t| {
                if !t.goal.trim().is_empty() {
                    Some(compact_line(&t.goal, 150))
                } else if !t.title.trim().is_empty() {
                    Some(compact_line(&t.title, 150))
                } else {
                    None
                }
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Work thread in progress.".to_string());

        let mut points: Vec<CatchUpPoint> = Vec::new();
        let push_point = |points: &mut Vec<CatchUpPoint>, candidate: String| {
            if points.len() >= 3 {
                return;
            }
            let cleaned = compact_line(&candidate, 140);
            if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(&purpose) {
                return;
            }
            if points
                .iter()
                .any(|existing| existing.text.eq_ignore_ascii_case(&cleaned))
            {
                return;
            }
            points.push(CatchUpPoint { text: cleaned });
        };

        if let Some(task) = task {
            if !task.latest_summary.trim().is_empty() {
                push_point(&mut points, task.latest_summary.clone());
            }
        }

        if let Some(view) = self.features.cards.plan_view.as_ref() {
            let belongs = self
                .artifact_by_id(&view.artifact_id)
                .is_some_and(|a| a.task_id == task_id);
            if belongs && view.previous_version.is_some() {
                let changed: Vec<&str> = view
                    .sections
                    .iter()
                    .filter(|s| s.status != PlanSectionStatus::Unchanged)
                    .map(|s| {
                        if s.heading.trim().is_empty() {
                            "Overview"
                        } else {
                            s.heading.trim()
                        }
                    })
                    .take(3)
                    .collect();
                if !changed.is_empty() {
                    push_point(
                        &mut points,
                        format!("Plan v{} updated: {}.", view.version, changed.join(", ")),
                    );
                }
            }
        }

        for decision in self
            .decisions
            .iter()
            .rev()
            .filter(|d| d.task_id == task_id && d.status == "resolved")
        {
            let answer = decision
                .answer
                .as_deref()
                .map(str::trim)
                .filter(|a| !a.is_empty());
            let line = match (decision.title.trim(), answer) {
                (title, Some(answer)) if !title.is_empty() => format!("Settled {title}: {answer}"),
                (_, Some(answer)) => format!("Settled: {answer}"),
                (title, None) if !title.is_empty() => format!("Settled {title}."),
                _ => continue,
            };
            push_point(&mut points, line);
        }

        for event in self
            .features
            .shell
            .recent_events
            .iter()
            .filter(|e| e.task_id.as_deref() == Some(task_id))
            .filter(|e| match since_ms {
                None => true,
                Some(since) => crate::logic::threads::time::parse_ms(&e.created_at)
                    .is_some_and(|ts| ts >= since),
            })
        {
            let label = match event.event_type.as_str() {
                "task_completed" => Some("Work finished since you last looked."),
                "task_turn_finished" => Some("New update from the agent since you last looked."),
                "decision_requested" => Some("A new decision was raised."),
                "decision_resolved" => Some("A previous decision was settled."),
                "artifact_published" | "artifact_updated" => Some("The plan or artifacts were updated."),
                _ => None,
            };
            if let Some(line) = label {
                push_point(&mut points, line.to_string());
            }
        }

        if points.is_empty() {
            if let Some(task) = task {
                push_point(&mut points, format!("Status: {}.", task.status.label()));
            } else {
                push_point(&mut points, "Ready for review.".to_string());
            }
        }

        ThreadCatchUp {
            purpose,
            points,
            generated_at: self.now_iso(),
            model: None,
            source: CatchUpSource::Facts,
        }
    }

    pub fn note_user_activity(&mut self) {
        if self.now_ms > 0 {
            self.features.cards.catch_up.last_activity_ms = Some(self.now_ms);
        }
    }

    pub(crate) fn on_window_blur(&mut self) {
        self.features.cards.catch_up.front_dwell_ms = 0;
    }

    fn is_user_active(&self) -> bool {
        self.features
            .cards
            .catch_up
            .last_activity_ms
            .is_some_and(|at| self.now_ms >= at && self.now_ms - at <= USER_ACTIVE_WINDOW_MS)
    }

    pub(crate) fn catch_up_tick_due_in(&self) -> Option<i64> {
        let cu = &self.features.cards.catch_up;
        let loading_due = cu
            .entries
            .values()
            .any(|e| e.open && e.loading)
            .then_some(1_000);
        let dwell_due = (self.now_ms > 0
            && self.native.window_focused
            && self.is_user_active()
            && cu.front_task_id.is_some()
            && !cu.front_seen_recorded)
            .then(|| (SEEN_DWELL_MS - cu.front_dwell_ms).clamp(250, 1_000));
        loading_due.into_iter().chain(dwell_due).min()
    }

    pub(crate) fn evaluate_card_catch_up(&mut self, elapsed_ms: i64) -> bool {
        if self.now_ms <= 0 {
            return false;
        }
        let mut changed = false;
        let slept = elapsed_ms >= SLEEP_GAP_MS;
        if slept {
            let cu = &mut self.features.cards.catch_up;
            cu.front_dwell_ms = 0;
            cu.front_seen_recorded = false;
            if elapsed_ms >= CATCH_UP_THRESHOLD_MS {
                cu.dismissed_this_visit.clear();
            }
        }

        changed |= self.sync_front_card_catch_up(if slept { 0 } else { elapsed_ms });
        changed |= self.expire_loading_catch_ups();
        changed
    }

    pub(crate) fn sync_front_card_catch_up(&mut self, active_elapsed_ms: i64) -> bool {
        let mut changed = false;
        let current_front = self.front_catch_up_card().map(|c| c.task_id);

        if current_front != self.features.cards.catch_up.front_task_id {
            let prev = self.features.cards.catch_up.front_task_id.take();
            let prev_seen = self.features.cards.catch_up.front_seen_recorded;
            if let Some(prev_id) = prev {
                self.features
                    .cards
                    .catch_up
                    .dismissed_this_visit
                    .remove(&prev_id);
                if prev_seen {
                    if let Some(entry) = self.features.cards.catch_up.entries.get_mut(&prev_id) {
                        if entry.open {
                            entry.open = false;
                            changed = true;
                        }
                    }
                }
            }
            let cu = &mut self.features.cards.catch_up;
            cu.front_task_id = current_front.clone();
            cu.front_dwell_ms = 0;
            cu.front_seen_recorded = false;
            cu.last_seen_touch_ms = None;
        }

        let Some(task_id) = current_front else {
            return changed;
        };
        if self.now_ms <= 0 {
            return changed;
        }

        let already_open = self
            .features
            .cards
            .catch_up
            .entries
            .get(&task_id)
            .is_some_and(|e| e.open);
        let dismissed = self
            .features
            .cards
            .catch_up
            .dismissed_this_visit
            .contains(&task_id);
        if !already_open && !dismissed {
            if let Some(last_seen) = self.prefs.thread_last_seen_ms.get(&task_id).copied() {
                if self.now_ms - last_seen >= CATCH_UP_THRESHOLD_MS {
                    if let Some(effect) =
                        self.open_catch_up_internal(&task_id, Some(last_seen), false)
                    {
                        self.pending_effects.push(effect);
                    }
                    changed = true;
                }
            }
        }

        if !self.native.window_focused {
            self.features.cards.catch_up.front_dwell_ms = 0;
            return changed;
        }

        if active_elapsed_ms > 0 && active_elapsed_ms < SLEEP_GAP_MS && self.is_user_active() {
            let now = self.now_ms;
            let cu = &mut self.features.cards.catch_up;
            cu.front_dwell_ms += active_elapsed_ms;
            if !cu.front_seen_recorded && cu.front_dwell_ms >= SEEN_DWELL_MS {
                cu.front_seen_recorded = true;
                cu.last_seen_touch_ms = Some(now);
                self.record_thread_seen(&task_id, now);
                changed = true;
            } else if cu.front_seen_recorded
                && cu
                    .last_seen_touch_ms
                    .is_none_or(|at| now - at >= SEEN_REFRESH_INTERVAL_MS)
            {
                cu.last_seen_touch_ms = Some(now);
                self.record_thread_seen(&task_id, now);
            }
        }
        changed
    }

    fn expire_loading_catch_ups(&mut self) -> bool {
        let now = self.now_ms;
        let timed_out: Vec<(String, Option<i64>)> = self
            .features
            .cards
            .catch_up
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry.open
                    && entry.loading
                    && entry
                        .requested_at_ms
                        .is_some_and(|started| now - started >= CATCH_UP_TIMEOUT_MS)
            })
            .map(|(task_id, entry)| (task_id.clone(), entry.since_ms))
            .collect();
        if timed_out.is_empty() {
            return false;
        }
        for (task_id, since_ms) in timed_out {
            let key = roger_protocol::ApiCommand::from(TaskCommand::CatchUp {
                task_id: task_id.clone(),
                body: ThreadCatchUpRequest::default(),
            })
            .key();
            self.requests.finished(&key, None);
            let facts = self.build_local_catch_up_facts(&task_id, since_ms);
            if let Some(entry) = self.features.cards.catch_up.entries.get_mut(&task_id) {
                entry.loading = false;
                entry.content = Some(facts);
                entry.updated_since = false;
            }
        }
        true
    }

    fn record_thread_seen(&mut self, task_id: &str, seen_ms: i64) {
        let key = task_id.to_string();
        self.edit_prefs(|prefs| {
            prefs.thread_last_seen_ms.insert(key, seen_ms);
        });
    }

    pub(crate) fn toggle_catch_up(&mut self, task_id: String) -> Option<BackendEffect> {
        if self
            .features
            .cards
            .catch_up
            .entries
            .get(&task_id)
            .is_some_and(|e| e.open)
        {
            self.close_catch_up(&task_id);
            return None;
        }
        self.features
            .cards
            .catch_up
            .dismissed_this_visit
            .remove(&task_id);
        let since_ms = self.prefs.thread_last_seen_ms.get(&task_id).copied();
        self.open_catch_up_internal(&task_id, since_ms, false)
    }

    pub(crate) fn close_catch_up(&mut self, task_id: &str) {
        self.features
            .cards
            .catch_up
            .dismissed_this_visit
            .insert(task_id.to_string());
        if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
            entry.open = false;
            entry.loading = false;
        }
    }

    pub(crate) fn refresh_catch_up(&mut self, task_id: String) -> Option<BackendEffect> {
        let since_ms = self
            .features
            .cards
            .catch_up
            .entries
            .get(&task_id)
            .and_then(|e| e.since_ms)
            .or_else(|| self.prefs.thread_last_seen_ms.get(&task_id).copied());
        self.open_catch_up_internal(&task_id, since_ms, true)
    }

    pub(crate) fn fold_catch_up(&mut self, task_id: &str) {
        if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
            entry.open = false;
            entry.loading = false;
            entry.updated_since = false;
        }
        self.features
            .cards
            .catch_up
            .dismissed_this_visit
            .insert(task_id.to_string());
        if self.now_ms > 0 {
            self.record_thread_seen(task_id, self.now_ms);
        }
    }

    pub(crate) fn mark_catch_up_updated(&mut self, task_id: &str) {
        if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
            if entry.open && !entry.loading && entry.content.is_some() {
                entry.updated_since = true;
            }
        }
    }

    fn open_catch_up_internal(
        &mut self,
        task_id: &str,
        since_ms: Option<i64>,
        refresh: bool,
    ) -> Option<BackendEffect> {
        if !self.connection.is_live() {
            let existing = self
                .features
                .cards
                .catch_up
                .entries
                .get(task_id)
                .and_then(|e| e.content.clone());
            let content = existing.unwrap_or_else(|| self.build_local_catch_up_facts(task_id, since_ms));
            self.features.cards.catch_up.entries.insert(
                task_id.to_string(),
                CardCatchUpEntry {
                    open: true,
                    loading: false,
                    since_ms,
                    updated_since: false,
                    content: Some(content),
                    requested_at_ms: None,
                },
            );
            return None;
        }

        let reuse = !refresh
            && self
                .features
                .cards
                .catch_up
                .entries
                .get(task_id)
                .is_some_and(|e| {
                    e.content.is_some()
                        && !e.updated_since
                        && e.since_ms == since_ms
                        && e.content
                            .as_ref()
                            .is_some_and(|c| c.source == CatchUpSource::Model)
                });
        if reuse {
            if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
                entry.open = true;
                entry.loading = false;
            }
            return None;
        }

        let now = self.now_ms;
        let entry = self
            .features
            .cards
            .catch_up
            .entries
            .entry(task_id.to_string())
            .or_default();
        entry.open = true;
        entry.loading = true;
        entry.since_ms = since_ms;
        entry.updated_since = false;
        entry.requested_at_ms = (now > 0).then_some(now);

        let command = TaskCommand::CatchUp {
            task_id: task_id.to_string(),
            body: ThreadCatchUpRequest {
                since: since_ms.map(iso),
                refresh,
            },
        };
        let effect = self.request(command);
        if effect.is_none() {
            let facts = self.build_local_catch_up_facts(task_id, since_ms);
            if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
                entry.loading = false;
                entry.content = Some(facts);
            }
        }
        effect
    }

    pub(crate) fn apply_catch_up_reply(&mut self, task_id: &str, reply: ThreadCatchUp) {
        let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) else {
            return;
        };
        let since_ms = entry.since_ms;
        let usable = !reply.purpose.trim().is_empty();
        let content = if usable {
            reply
        } else {
            self.build_local_catch_up_facts(task_id, since_ms)
        };
        if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
            entry.loading = false;
            entry.updated_since = false;
            entry.content = Some(content);
        }
    }

    pub(crate) fn apply_catch_up_failure(&mut self, task_id: &str) {
        let Some(since_ms) = self
            .features
            .cards
            .catch_up
            .entries
            .get(task_id)
            .filter(|e| e.loading)
            .map(|e| e.since_ms)
        else {
            return;
        };
        let facts = self.build_local_catch_up_facts(task_id, since_ms);
        if let Some(entry) = self.features.cards.catch_up.entries.get_mut(task_id) {
            entry.loading = false;
            entry.updated_since = false;
            entry.content = Some(facts);
        }
    }

    pub(crate) fn prune_thread_last_seen(&mut self) {
        if !self.connection.is_live() {
            return;
        }
        let known: HashSet<String> = self.every_task().map(|t| t.id.clone()).collect();
        let stale: Vec<String> = self
            .prefs
            .thread_last_seen_ms
            .keys()
            .filter(|id| !known.contains(*id))
            .cloned()
            .collect();
        if !stale.is_empty() {
            self.edit_prefs(|prefs| {
                for id in &stale {
                    prefs.thread_last_seen_ms.remove(id);
                }
            });
        }
        self.features
            .cards
            .catch_up
            .entries
            .retain(|id, _| known.contains(id));
    }

    pub(crate) fn remove_catch_up_for_task(&mut self, task_id: &str) {
        self.features.cards.catch_up.entries.remove(task_id);
        self.features
            .cards
            .catch_up
            .dismissed_this_visit
            .remove(task_id);
        if self.prefs.thread_last_seen_ms.contains_key(task_id) {
            let key = task_id.to_string();
            self.edit_prefs(|prefs| {
                prefs.thread_last_seen_ms.remove(&key);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ApiError;
    use crate::prefs::UiPrefs;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, NativeEvent, UiAction};
    use roger_protocol::{
        ApiCommand, ApiResponse, OrchDecision, OrchDecisionOption, OrchDecisionQuestion,
        OrchEvent, OrchTask, OrchestratorSnapshot, TaskReply,
    };

    const T0: i64 = 1_798_320_000_000;

    fn plan_state() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.canvas_mode = CanvasMode::Cards;
        state.native.window_focused = true;
        state.tasks.push(OrchTask {
            id: "task_plan".into(),
            title: "Plan the late fee".into(),
            goal: "Charge a small late fee on overdue receipts without breaking refunds.".into(),
            latest_summary: "Drafted the v2 fee rules with a £10 cap.".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        });
        state.tasks.push(OrchTask {
            id: "task_other".into(),
            title: "Other thread".into(),
            goal: "Unrelated work.".into(),
            status: OrchTaskStatus::ReadyToShip,
            ..Default::default()
        });
        state.decisions.push(OrchDecision {
            id: "dec_plan".into(),
            task_id: "task_plan".into(),
            kind: "plan".into(),
            title: "Late fee plan".into(),
            status: "pending".into(),
            questions: vec![
                OrchDecisionQuestion {
                    id: "q1".into(),
                    prompt: "Where should the cap live?".into(),
                    section_heading: Some("Fee cap".into()),
                    options: vec![OrchDecisionOption {
                        id: "opt_a".into(),
                        label: "In config".into(),
                        description: None,
                        recommended: true,
                    }],
                    allow_custom: true,
                },
                OrchDecisionQuestion {
                    id: "q2".into(),
                    prompt: "How should refunds handle fees?".into(),
                    section_heading: Some("Refunds".into()),
                    options: vec![OrchDecisionOption {
                        id: "opt_b".into(),
                        label: "Refund proportionally".into(),
                        description: None,
                        recommended: true,
                    }],
                    allow_custom: true,
                },
            ],
            ..Default::default()
        });
        state
    }

    #[test]
    fn first_sight_does_not_auto_open_and_five_seconds_focused_active_records_seen() {
        let mut state = plan_state();
        state.tick(T0);
        state.note_user_activity();
        assert!(state.card_catch_up("task_plan").is_none());
        assert!(state.take_effects().is_empty());

        state.tick(T0 + 4_000);
        assert_eq!(state.prefs.thread_last_seen_ms.get("task_plan"), None);

        state.tick(T0 + 5_000);
        assert_eq!(
            state.prefs.thread_last_seen_ms.get("task_plan"),
            Some(&(T0 + 5_000))
        );
        assert!(state.card_catch_up("task_plan").is_none());
    }

    #[test]
    fn unfocused_or_idle_viewing_never_records_seen() {
        let mut state = plan_state();
        state.tick(T0);
        state.note_user_activity();
        state.apply_native_event(NativeEvent::WindowFocused(false));
        state.tick(T0 + 3_000);
        state.tick(T0 + 6_000);
        assert_eq!(state.prefs.thread_last_seen_ms.get("task_plan"), None);

        state.apply_native_event(NativeEvent::WindowFocused(true));
        state.tick(T0 + 70_000);
        state.tick(T0 + 76_000);
        assert_eq!(state.prefs.thread_last_seen_ms.get("task_plan"), None);
    }

    #[test]
    fn returning_after_an_hour_opens_catch_up_only_for_front_card_and_stays_open_mid_read() {
        let mut state = plan_state();
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_plan".into(), T0);
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_other".into(), T0);

        let later = T0 + 3 * 3_600_000;
        state.tick(later);
        state.note_user_activity();

        let entry = state.card_catch_up("task_plan").expect("catch-up opened");
        assert!(entry.open);
        assert!(entry.loading);
        assert_eq!(entry.since_ms, Some(T0));
        assert_eq!(
            state.catch_up_last_seen_label(entry).as_deref(),
            Some("Last seen 3h ago")
        );
        assert!(state.card_catch_up("task_other").is_none());

        let effects = state.take_effects();
        assert_eq!(effects.len(), 1);
        assert!(matches!(
            &effects[0],
            BackendEffect::Api(cmd)
                if matches!(
                    cmd.as_ref(),
                    ApiCommand::Task(TaskCommand::CatchUp { task_id, body })
                        if task_id == "task_plan" && !body.refresh && body.since.is_some()
                )
        ));

        state.tick(later + 6_000);
        let still_open = state.card_catch_up("task_plan").unwrap();
        assert!(still_open.open);
        assert_eq!(still_open.since_ms, Some(T0));
        assert_eq!(
            state.prefs.thread_last_seen_ms.get("task_plan"),
            Some(&(later + 6_000))
        );
    }

    #[test]
    fn sleep_does_not_count_as_dwell_and_waking_after_an_hour_opens_catch_up() {
        let mut state = plan_state();
        state.tick(T0);
        state.note_user_activity();
        state.tick(T0 + 2_000);
        assert_eq!(state.prefs.thread_last_seen_ms.get("task_plan"), None);

        let after_short_sleep = T0 + 2_000 + 60_000;
        state.tick(after_short_sleep);
        assert_eq!(state.prefs.thread_last_seen_ms.get("task_plan"), None);

        state.note_user_activity();
        state.tick(after_short_sleep + 5_000);
        assert_eq!(
            state.prefs.thread_last_seen_ms.get("task_plan"),
            Some(&(after_short_sleep + 5_000))
        );

        let after_long_sleep = after_short_sleep + 5_000 + 2 * 3_600_000;
        state.tick(after_long_sleep);
        let entry = state
            .card_catch_up("task_plan")
            .expect("catch-up opened after sleep");
        assert!(entry.open);
        assert_eq!(
            state.catch_up_last_seen_label(entry).as_deref(),
            Some("Last seen 2h ago")
        );
    }

    #[test]
    fn timeout_and_failure_fall_back_to_facts_without_error() {
        let mut state = plan_state();
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_plan".into(), T0);
        let later = T0 + 2 * 3_600_000;
        state.tick(later);
        let _ = state.take_effects();

        state.tick(later + CATCH_UP_TIMEOUT_MS);
        let entry = state.card_catch_up("task_plan").unwrap();
        assert!(entry.open);
        assert!(!entry.loading);
        let content = entry.content.as_ref().unwrap();
        assert_eq!(content.source, CatchUpSource::Facts);
        assert!(content.purpose.contains("Charge a small late fee"));
        assert!(!content.points.is_empty());

        let effect = state.apply_action(CardsAction::RefreshCatchUp("task_plan".into()).into());
        assert!(effect.is_some());
        let cmd = ApiCommand::Task(TaskCommand::CatchUp {
            task_id: "task_plan".into(),
            body: ThreadCatchUpRequest {
                since: Some(iso(T0)),
                refresh: true,
            },
        });
        state.apply_failure(&cmd, &ApiError::local("offline"));
        assert!(state.features.shell.toasts.is_empty());
        let after_fail = state.card_catch_up("task_plan").unwrap();
        assert!(!after_fail.loading);
        assert_eq!(
            after_fail.content.as_ref().unwrap().source,
            CatchUpSource::Facts
        );
    }

    #[test]
    fn new_activity_marks_updated_since_without_overwriting_and_answering_folds_away() {
        let mut state = plan_state();
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_plan".into(), T0);
        state.tick(T0 + 2 * 3_600_000);
        let cmd = ApiCommand::Task(TaskCommand::CatchUp {
            task_id: "task_plan".into(),
            body: ThreadCatchUpRequest {
                since: Some(iso(T0)),
                refresh: false,
            },
        });
        state.apply_response(
            &cmd,
            ApiResponse::Task(TaskReply::CatchUp(Box::new(ThreadCatchUp {
                purpose: "Add late fee.".into(),
                points: vec![CatchUpPoint {
                    text: "Cap set to £10.".into(),
                }],
                generated_at: iso(T0 + 2 * 3_600_000),
                model: Some("claude".into()),
                source: CatchUpSource::Model,
            }))),
        );

        state.apply_orch_event(OrchEvent::TaskTurnFinished {
            task_id: "task_plan".into(),
            title: String::new(),
            summary: "Added refund edge cases.".into(),
            assistant_message: String::new(),
        });
        let entry = state.card_catch_up("task_plan").unwrap();
        assert!(entry.open);
        assert!(entry.updated_since);
        assert_eq!(entry.content.as_ref().unwrap().purpose, "Add late fee.");

        state.apply_action(UiAction::ApproveDecision {
            decision_id: "dec_plan".into(),
        });
        let folded = state.card_catch_up("task_plan").unwrap();
        assert!(!folded.open);
    }

    #[test]
    fn needs_line_comes_from_live_state_for_open_decisions_and_ready_to_approve() {
        let mut state = plan_state();
        let card = state.selected_deck_card().unwrap();
        let need = state.compute_catch_up_needs(&card);
        assert_eq!(need.text, "Open decisions: Fee cap, Refunds");
        assert_eq!(need.tone, CatchUpNeedTone::Warning);

        state.apply_action(
            CardsAction::PickOption {
                decision_id: "dec_plan".into(),
                question_id: "q1".into(),
                option_id: Some("opt_a".into()),
            }
            .into(),
        );
        assert_eq!(
            state.compute_catch_up_needs(&card).text,
            "Open decision: Refunds"
        );

        state.apply_action(
            CardsAction::PickOption {
                decision_id: "dec_plan".into(),
                question_id: "q2".into(),
                option_id: Some("opt_b".into()),
            }
            .into(),
        );
        let ready = state.compute_catch_up_needs(&card);
        assert_eq!(ready.text, "Ready to approve");
        assert_eq!(ready.tone, CatchUpNeedTone::Success);
    }

    #[test]
    fn prefs_deserialize_default_and_prune_gone_threads() {
        let parsed: UiPrefs = serde_json::from_str("{}").unwrap();
        assert!(parsed.thread_last_seen_ms.is_empty());

        let mut state = plan_state();
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_plan".into(), T0);
        state
            .prefs
            .thread_last_seen_ms
            .insert("task_gone".into(), T0);
        state.apply_snapshot(OrchestratorSnapshot {
            tasks: state.tasks.clone(),
            decisions: state.decisions.clone(),
            ..Default::default()
        });
        assert!(state.prefs.thread_last_seen_ms.contains_key("task_plan"));
        assert!(!state.prefs.thread_last_seen_ms.contains_key("task_gone"));
    }
}
