use super::inline_quote::{format_inline_quote, has_note_commentary, INLINE_QUOTE_MAX_CHARS};
use super::plan_card::{
    answer_lines, build_initial_plan_answers, files_for, is_plan_decision, normalize_plan_heading,
    plan_questions, FilesByQuestion, PlanAnswer, PlanAnswers, PlanSection, DEFAULT_USE_BUILD_MODEL,
    PLAN_OTHER_OPTION_ID,
};
use super::text::{is_blank, non_empty, parse_timestamp_ms, trim};
use roger_protocol::{
    Attachment, OrchDecision, OrchDecisionOption, OrchDecisionQuestion, OrchPlanQuote,
    OrchPlanReply,
};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct PlanDraft {
    pub note: String,
    pub quotes: Vec<OrchPlanQuote>,
    pub answers: PlanAnswers,
    /// why: remembered so that a note is not sent twice.
    pub sent_notes: HashMap<String, String>,
    /// why: remembered so that a file is not sent twice.
    pub sent_files: HashMap<String, Vec<String>>,
    pub selected_option_id: String,
    pub step_index: usize,
    pub visited_max_step: usize,
    pub use_build_model: bool,
}

pub fn create_plan_draft(decision: &OrchDecision) -> PlanDraft {
    let options = &decision.options;
    let recommended = options.iter().find(|o| o.recommended).or(options.first());
    PlanDraft {
        note: String::new(),
        quotes: Vec::new(),
        answers: build_initial_plan_answers(&plan_questions(decision)),
        sent_notes: HashMap::new(),
        sent_files: HashMap::new(),
        selected_option_id: recommended
            .map_or(PLAN_OTHER_OPTION_ID, |o| o.id.as_str())
            .to_string(),
        step_index: 0,
        visited_max_step: 0,
        use_build_model: DEFAULT_USE_BUILD_MODEL,
    }
}

pub fn track_plan_quote(
    quotes: &mut Vec<OrchPlanQuote>,
    quoted_text: &str,
    section_heading: Option<&str>,
) {
    let text = trim(quoted_text);
    let label = format_inline_quote(text, INLINE_QUOTE_MAX_CHARS);
    if !label.is_empty() {
        quotes.push(OrchPlanQuote {
            label,
            text: text.to_string(),
            section_heading: section_heading.map(str::to_string),
        });
    }
}

/// why: two passages can share a truncated label, so the most recently quoted ones win.
pub fn active_plan_quotes<'a>(note: &str, quotes: &'a [OrchPlanQuote]) -> Vec<&'a OrchPlanQuote> {
    let mut remaining: HashMap<&str, usize> = HashMap::new();
    let mut kept: Vec<_> = quotes
        .iter()
        .rev()
        .filter(|quote| {
            let left = remaining
                .entry(&quote.label)
                .or_insert_with(|| note.matches(&quote.label).count());
            let is_active = *left > 0;
            *left = left.saturating_sub(1);
            is_active
        })
        .collect();
    kept.reverse();
    kept
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanSendRoute {
    Replies,
    NeedsNote,
    HeldNote,
    Nothing,
    Default,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlanSend<'a> {
    pub note: &'a str,
    pub active_quotes: usize,
    pub open_replies: usize,
    pub attachments: usize,
    pub unsent_decision_notes: usize,
}

pub fn route_plan_send(send: PlanSend<'_>) -> PlanSendRoute {
    if send.active_quotes > 0 {
        return if has_note_commentary(send.note) {
            PlanSendRoute::Replies
        } else {
            PlanSendRoute::NeedsNote
        };
    }
    if send.open_replies == 0 {
        return PlanSendRoute::Default;
    }
    if !is_blank(send.note) || send.attachments > 0 || send.unsent_decision_notes > 0 {
        PlanSendRoute::HeldNote
    } else {
        PlanSendRoute::Nothing
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanQuoteGroup<'a> {
    pub heading: Option<&'a str>,
    pub quotes: Vec<&'a OrchPlanQuote>,
}

pub fn group_plan_quotes(quotes: &[OrchPlanQuote]) -> Vec<PlanQuoteGroup<'_>> {
    let mut groups: Vec<PlanQuoteGroup<'_>> = Vec::new();
    for quote in quotes {
        let heading = non_empty(quote.section_heading.as_deref());
        match groups.iter_mut().find(|group| group.heading == heading) {
            Some(group) => group.quotes.push(quote),
            None => groups.push(PlanQuoteGroup {
                heading,
                quotes: vec![quote],
            }),
        }
    }
    groups
}

pub fn find_plan_section_id<'a>(sections: &'a [PlanSection], heading: &str) -> Option<&'a str> {
    if heading.is_empty() {
        return None;
    }
    let exact = sections.iter().find(|s| s.heading == heading);
    let section = exact.or_else(|| {
        let target = normalize_plan_heading(heading);
        sections
            .iter()
            .find(|s| normalize_plan_heading(&s.heading) == target)
    });
    section.map(|s| s.id.as_str())
}

fn decision_note_text(answer: &PlanAnswer) -> &str {
    trim(if answer.is_custom() {
        &answer.custom_text
    } else {
        &answer.note
    })
}

fn has_unsent_note(
    question: &OrchDecisionQuestion,
    draft: &PlanDraft,
    files: &FilesByQuestion,
) -> bool {
    let id = &question.id;
    let text = draft.answers.get(id).map_or("", decision_note_text);
    let sent_files = draft.sent_files.get(id);
    (!text.is_empty() && draft.sent_notes.get(id).map(String::as_str) != Some(text))
        || files_for(files, id)
            .iter()
            .any(|file| !sent_files.is_some_and(|sent| sent.contains(&file.id)))
}

pub fn unsent_decision_notes<'a>(
    questions: &[&'a OrchDecisionQuestion],
    draft: &PlanDraft,
    files: &FilesByQuestion,
) -> Vec<&'a OrchDecisionQuestion> {
    let mut unsent = questions.to_vec();
    unsent.retain(|question| has_unsent_note(question, draft, files));
    unsent
}

pub fn mark_decision_notes_sent(questions: &[&OrchDecisionQuestion], draft: &mut PlanDraft) {
    for question in questions {
        let text = draft
            .answers
            .get(&question.id)
            .map_or("", decision_note_text);
        if !text.is_empty() {
            draft
                .sent_notes
                .insert(question.id.clone(), text.to_string());
        }
    }
}

pub fn mark_decision_files_sent(
    questions: &[&OrchDecisionQuestion],
    draft: &mut PlanDraft,
    files: &FilesByQuestion,
) {
    for question in questions {
        for file in files_for(files, &question.id) {
            let sent = draft.sent_files.entry(question.id.clone()).or_default();
            if !sent.contains(&file.id) {
                sent.push(file.id.clone());
            }
        }
    }
}

pub fn format_held_plan_note(
    questions: &[&OrchDecisionQuestion],
    draft: &PlanDraft,
    discourse: &str,
    section_headings: &HashMap<String, String>,
    files: &FilesByQuestion,
) -> String {
    let mut lines = Vec::new();
    for (index, question) in questions.iter().enumerate() {
        if !has_unsent_note(question, draft, files) {
            continue;
        }
        if lines.is_empty() {
            lines.push("Decision notes:".to_string());
        }
        lines.extend(answer_lines(
            index,
            question,
            draft.answers.get(&question.id),
            section_headings,
            files_for(files, &question.id),
        ));
    }
    let discourse = trim(discourse);
    if !discourse.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(discourse.to_string());
    }
    lines.join("\n")
}

fn same_options(a: &[OrchDecisionOption], b: &[OrchDecisionOption]) -> bool {
    fn shown(option: &OrchDecisionOption) -> (&str, &str) {
        let description = option.description.as_deref().unwrap_or_default();
        (&option.label, description)
    }
    a.iter().map(shown).eq(b.iter().map(shown))
}

// why: option ids may be regenerated between versions, so unchanged options match by position.
fn map_option_id<'a>(
    option_id: &'a str,
    from: &[OrchDecisionOption],
    to: &'a [OrchDecisionOption],
) -> Option<&'a str> {
    if option_id == PLAN_OTHER_OPTION_ID {
        return Some(option_id);
    }
    let at = from.iter().position(|o| o.id == option_id)?;
    to.get(at).map(|o| o.id.as_str())
}

fn unchanged_question<'a>(
    question: &OrchDecisionQuestion,
    previous: &[&'a OrchDecisionQuestion],
) -> Option<&'a OrchDecisionQuestion> {
    previous
        .iter()
        .copied()
        .find(|p| p.prompt == question.prompt && same_options(&p.options, &question.options))
}

pub fn plan_note_draft_key(decision_id: &str) -> String {
    format!("orch-dec:{decision_id}")
}

pub fn plan_question_draft_key(decision_id: &str, question_id: &str) -> String {
    format!("orch-dec:{decision_id}:{question_id}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFileMove {
    pub from: String,
    pub to: String,
}

pub fn plan_file_moves(previous: &OrchDecision, next: &OrchDecision) -> Vec<PlanFileMove> {
    let previous_questions = plan_questions(previous);
    let note = PlanFileMove {
        from: plan_note_draft_key(&previous.id),
        to: plan_note_draft_key(&next.id),
    };
    let questions = plan_questions(next).into_iter().filter_map(|question| {
        let before = unchanged_question(question, &previous_questions)?;
        Some(PlanFileMove {
            from: plan_question_draft_key(&previous.id, &before.id),
            to: plan_question_draft_key(&next.id, &question.id),
        })
    });
    [note].into_iter().chain(questions).collect()
}

pub fn carry_over_plan_draft(
    previous: &OrchDecision,
    draft: &PlanDraft,
    next: &OrchDecision,
) -> PlanDraft {
    let mut out = create_plan_draft(next);
    out.note = draft.note.clone();
    out.quotes = draft.quotes.clone();
    out.use_build_model = draft.use_build_model;
    if same_options(&previous.options, &next.options) {
        let selected = map_option_id(&draft.selected_option_id, &previous.options, &next.options);
        if let Some(id) = selected {
            out.selected_option_id = id.to_string();
        }
    }

    let previous_questions = plan_questions(previous);
    for question in plan_questions(next) {
        let Some(before) = unchanged_question(question, &previous_questions) else {
            continue;
        };
        let Some(answer) = draft.answers.get(&before.id) else {
            continue;
        };
        let mapped = map_option_id(&answer.option_id, &before.options, &question.options);
        let Some(option_id) = mapped else {
            continue;
        };
        let was_sent = draft.sent_notes.get(&before.id).map(String::as_str)
            == Some(decision_note_text(answer));
        let mut carried = PlanAnswer {
            option_id: option_id.to_string(),
            ..answer.clone()
        };
        if carried.is_custom() {
            if was_sent {
                let text = trim(&answer.custom_text).to_string();
                out.sent_notes.insert(question.id.clone(), text);
            }
            if let Some(files) = draft.sent_files.get(&before.id) {
                out.sent_files.insert(question.id.clone(), files.clone());
            }
        } else if was_sent {
            carried.note.clear();
        }
        out.answers.insert(question.id.clone(), carried);
    }
    out
}

fn time_of(value: &str) -> i64 {
    parse_timestamp_ms(value).unwrap_or(0)
}

pub fn find_previous_plan_decision<'a>(
    decisions: &'a [OrchDecision],
    current: &OrchDecision,
) -> Option<&'a OrchDecision> {
    let current_time = time_of(&current.created_at);
    let mut previous: Option<(&OrchDecision, i64)> = None;
    for decision in decisions {
        if decision.id == current.id
            || decision.task_id != current.task_id
            || !is_plan_decision(decision)
        {
            continue;
        }
        let time = time_of(&decision.created_at);
        if time <= current_time && previous.is_none_or(|(_, latest)| time > latest) {
            previous = Some((decision, time));
        }
    }
    previous.map(|(decision, _)| decision)
}

pub fn find_previous_plan_replies<'a>(
    decisions: &[OrchDecision],
    replies: &'a [OrchPlanReply],
    current: &OrchDecision,
) -> Vec<&'a OrchPlanReply> {
    let Some(previous) = find_previous_plan_decision(decisions, current) else {
        return Vec::new();
    };
    let mut finished = replies_for_decision(replies, &previous.id);
    finished.retain(|reply| reply.status != "open");
    finished
}

pub fn replies_for_decision<'a>(
    replies: &'a [OrchPlanReply],
    decision_id: &str,
) -> Vec<&'a OrchPlanReply> {
    let mut own: Vec<_> = replies
        .iter()
        .filter(|reply| reply.decision_id == decision_id)
        .collect();
    own.sort_by_key(|reply| reply.position);
    own
}

pub fn open_plan_replies<'a>(
    replies: &'a [OrchPlanReply],
    decision_id: &str,
) -> Vec<&'a OrchPlanReply> {
    let mut open = replies_for_decision(replies, decision_id);
    open.retain(|reply| reply.kind == "reply" && reply.status == "open");
    open
}

fn is_older(candidate: &str, existing: &str) -> bool {
    let (candidate_time, existing_time) = (time_of(candidate), time_of(existing));
    if candidate_time != existing_time {
        return candidate_time < existing_time;
    }
    // why: parsed times stop at milliseconds, so ties fall back to the raw strings.
    candidate.len() == existing.len() && candidate < existing
}

/// why: an older copy of a reply must not replace a newer one.
pub fn merge_plan_reply(replies: &mut Vec<OrchPlanReply>, incoming: OrchPlanReply) -> bool {
    match replies.iter_mut().find(|reply| reply.id == incoming.id) {
        Some(existing) if is_older(&incoming.updated_at, &existing.updated_at) => return false,
        Some(existing) => *existing = incoming,
        None => replies.push(incoming),
    }
    true
}

/// why: the snapshot decides which replies exist, but a newer copy already got from an event wins.
pub fn merge_plan_reply_snapshot(
    replies: &mut Vec<OrchPlanReply>,
    snapshot: impl IntoIterator<Item = OrchPlanReply>,
) {
    let mut current: HashMap<String, OrchPlanReply> = replies
        .drain(..)
        .map(|reply| (reply.id.clone(), reply))
        .collect();
    replies.extend(snapshot.into_iter().map(|incoming| {
        current
            .remove(&incoming.id)
            .filter(|existing| is_older(&incoming.updated_at, &existing.updated_at))
            .unwrap_or(incoming)
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanReplyState {
    Working,
    Failed,
    Ready,
    Answered,
    Waiting,
}

pub fn plan_reply_state(reply: &OrchPlanReply) -> PlanReplyState {
    if reply.working {
        PlanReplyState::Working
    } else if non_empty(reply.error.as_deref()).is_some() {
        PlanReplyState::Failed
    } else if reply.proposed_change.is_some() {
        PlanReplyState::Ready
    } else if reply.messages.iter().any(|m| m.role == "assistant") {
        PlanReplyState::Answered
    } else {
        PlanReplyState::Waiting
    }
}

pub fn next_reply_after<'a>(
    replies: &'a [OrchPlanReply],
    finished: &OrchPlanReply,
) -> Option<&'a str> {
    let mut open = open_plan_replies(replies, &finished.decision_id);
    open.retain(|reply| reply.id != finished.id);
    open.iter()
        .find(|reply| reply.position > finished.position)
        .or(open.first())
        .map(|reply| reply.id.as_str())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueuedPlanFeedback {
    pub content: String,
    pub attachments: Vec<Attachment>,
    pub error: Option<String>,
}

pub fn append_queued_feedback(queued: &mut Option<QueuedPlanFeedback>, next: QueuedPlanFeedback) {
    let Some(queued) = queued else {
        *queued = Some(next);
        return;
    };
    if !queued.content.is_empty() && !next.content.is_empty() {
        queued.content.push('\n');
    }
    queued.content.push_str(&next.content);
    queued.attachments.extend(next.attachments);
    queued.error = None;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanReplyPosition {
    pub index: usize,
    pub total: usize,
}

pub fn plan_reply_position(replies: &[OrchPlanReply], reply: &OrchPlanReply) -> PlanReplyPosition {
    let mut all = replies_for_decision(replies, &reply.decision_id);
    all.retain(|other| other.kind == "reply");
    PlanReplyPosition {
        index: all
            .iter()
            .position(|other| other.id == reply.id)
            .map_or(0, |at| at + 1),
        total: all.len(),
    }
}

pub fn format_changes_waiting(replies: &[OrchPlanReply], decision_id: &str) -> String {
    let waiting = replies
        .iter()
        .filter(|reply| reply.decision_id == decision_id && reply.status == "applied")
        .count();
    match waiting {
        0 => String::new(),
        1 => "1 change waiting".to_string(),
        count => format!("{count} changes waiting"),
    }
}

pub fn format_reply_status_line(replies: &[OrchPlanReply], reply: &OrchPlanReply) -> String {
    let own = || {
        replies
            .iter()
            .filter(|other| other.decision_id == reply.decision_id && other.kind == "reply")
    };
    let open = own().filter(|other| other.status == "open").count();
    let waiting = format_changes_waiting(replies, &reply.decision_id);
    if open <= 1 {
        return if !waiting.is_empty() {
            format!("{waiting}. Finishing this updates the plan.")
        } else if reply.proposed_change.is_some() {
            "Applying this updates the plan.".to_string()
        } else {
            "Dismissing this leaves the plan as it is.".to_string()
        };
    }
    let prefix = if waiting.is_empty() {
        String::new()
    } else {
        format!("{waiting}. ")
    };
    let scope = if open == own().count() {
        "all"
    } else {
        "the last"
    };
    format!("{prefix}The plan updates once {scope} {open} replies are finished.")
}
