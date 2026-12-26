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
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the user has entered on a Plan Card and not submitted yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanDraft {
    pub note: String,
    pub quotes: Vec<OrchPlanQuote>,
    pub answers: PlanAnswers,
    /// Decision-note text already sent to the thread, by question id, so it is not sent twice.
    pub sent_notes: HashMap<String, String>,
    /// Ids of files already sent to the thread, by question id.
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

// --- Quotes ----------------------------------------------------------------------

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

/// Quotes whose label is still in the note, one per occurrence. Two passages can share a truncated
/// label, so the most recently quoted ones win.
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
    /// Start a reply for the quoted passages.
    Replies,
    /// The note only quotes; ask the user to say something about it.
    NeedsNote,
    /// Hold the note until the open replies are finished.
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

// --- Decision notes ----------------------------------------------------------------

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

/// Questions with a note or a file the thread has not received.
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

/// Body of a note held for the combined update: only the decisions the user wrote something on.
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

// --- Draft carry-over --------------------------------------------------------------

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

/// Key of the files waiting on a decision's note.
pub fn plan_note_draft_key(decision_id: &str) -> String {
    format!("orch-dec:{decision_id}")
}

/// Key of the files waiting on one question of a decision.
pub fn plan_question_draft_key(decision_id: &str, question_id: &str) -> String {
    format!("orch-dec:{decision_id}:{question_id}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFileMove {
    pub from: String,
    pub to: String,
}

/// Where files waiting on one plan version go when the next one replaces it.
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

/// Starts the draft for a new plan version from what the user had on the previous one.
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

// --- Plan history ------------------------------------------------------------------

fn time_of(value: &str) -> i64 {
    parse_timestamp_ms(value).unwrap_or(0)
}

/// The plan decision immediately before `current` on the same task.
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

// --- Replies -----------------------------------------------------------------------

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

/// Adds or replaces a reply unless a newer copy is there already; returns whether it was used.
pub fn merge_plan_reply(replies: &mut Vec<OrchPlanReply>, incoming: OrchPlanReply) -> bool {
    match replies.iter_mut().find(|reply| reply.id == incoming.id) {
        Some(existing) if is_older(&incoming.updated_at, &existing.updated_at) => return false,
        Some(existing) => *existing = incoming,
        None => replies.push(incoming),
    }
    true
}

/// The snapshot decides which replies exist; a newer copy already received from an event wins.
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

/// After finishing a reply: the next open reply of the same plan, wrapping.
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
    /// Why the last attempt to send it failed.
    pub error: Option<String>,
}

/// Feedback sent while a reply is working goes out as one message, one entry per line.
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

/// Place of a reply among its plan's replies, counting from 1 and leaving out held notes.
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

// --- Copy --------------------------------------------------------------------------

/// Applied changes held until the last reply is finished; empty when there are none.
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

/// Footer line of a reply: what has to happen before the plan changes.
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

pub fn decision_card_key(decision_id: &str) -> String {
    format!("decision:{decision_id}")
}

#[cfg(test)]
mod tests {
    use super::super::inline_quote::insert_inline_quote;
    use super::*;
    use roger_protocol::{OrchDecisionChatMessage, OrchPlanChange};
    use std::slice::from_ref;

    fn reply(id: &str) -> OrchPlanReply {
        OrchPlanReply {
            id: id.to_string(),
            decision_id: "dec-1".to_string(),
            kind: "reply".to_string(),
            status: "open".to_string(),
            position: id[1..].parse().unwrap(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            ..OrchPlanReply::default()
        }
    }

    fn with_status(id: &str, status: &str) -> OrchPlanReply {
        OrchPlanReply {
            status: status.to_string(),
            ..reply(id)
        }
    }

    fn held_note(id: &str) -> OrchPlanReply {
        OrchPlanReply {
            kind: "note".to_string(),
            ..with_status(id, "applied")
        }
    }

    fn of_plan(decision_id: &str, reply: OrchPlanReply) -> OrchPlanReply {
        OrchPlanReply {
            decision_id: decision_id.to_string(),
            ..reply
        }
    }

    fn updated(updated_at: &str) -> OrchPlanReply {
        OrchPlanReply {
            updated_at: updated_at.to_string(),
            ..reply("r1")
        }
    }

    fn option(id: &str, label: &str, recommended: bool) -> OrchDecisionOption {
        OrchDecisionOption {
            id: id.to_string(),
            label: label.to_string(),
            description: None,
            recommended,
        }
    }

    fn question(id: &str, prompt: &str) -> OrchDecisionQuestion {
        OrchDecisionQuestion {
            id: id.to_string(),
            prompt: prompt.to_string(),
            options: vec![
                option(&format!("{id}-a"), "A", true),
                option(&format!("{id}-b"), "B", false),
            ],
            ..OrchDecisionQuestion::default()
        }
    }

    fn plan(id: &str, questions: Vec<OrchDecisionQuestion>) -> OrchDecision {
        OrchDecision {
            id: id.to_string(),
            task_id: "task-1".to_string(),
            kind: "plan".to_string(),
            questions,
            ..OrchDecision::default()
        }
    }

    fn answer(option_id: &str, custom_text: &str, note: &str) -> PlanAnswer {
        PlanAnswer {
            option_id: option_id.to_string(),
            custom_text: custom_text.to_string(),
            note: note.to_string(),
        }
    }

    fn file(id: &str) -> Attachment {
        Attachment {
            id: id.to_string(),
            filename: format!("{id}.png"),
            original_name: "shot.png".to_string(),
            ..Attachment::default()
        }
    }

    fn tracked(quotes: &[(&str, Option<&str>)]) -> Vec<OrchPlanQuote> {
        let mut out = Vec::new();
        for (text, heading) in quotes {
            track_plan_quote(&mut out, text, *heading);
        }
        out
    }

    #[test]
    fn a_quote_keeps_its_full_text_and_section() {
        let long = "Not certain: it depends on the test server rejecting a second upload for this document";
        let quotes = tracked(&[(long, Some("The staging check")), ("  ", None)]);
        let note = insert_inline_quote("", long, None).unwrap().text;
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].text, long);
        assert_ne!(quotes[0].label, format!("“{long}”"));
        assert!(note.contains(&quotes[0].label));
        assert_eq!(
            quotes[0].section_heading.as_deref(),
            Some("The staging check")
        );
    }

    #[test]
    fn a_quote_counts_while_its_label_is_in_the_note() {
        let quotes = tracked(&[("first point", None), ("second point", None)]);
        assert_eq!(
            active_plan_quotes("“second point” why?", &quotes),
            [&quotes[1]]
        );
        assert!(active_plan_quotes("no quotes left", &quotes).is_empty());
    }

    #[test]
    fn a_repeated_label_counts_once_per_occurrence_newest_first() {
        let quotes = tracked(&[("same", Some("One")), ("same", Some("Two"))]);
        assert_eq!(active_plan_quotes("“same” and “same”", &quotes).len(), 2);
        assert_eq!(active_plan_quotes("“same”", &quotes), [&quotes[1]]);
    }

    #[test]
    fn routes_a_send_by_quotes_replies_and_text() {
        let send = |note, active_quotes, open_replies, unsent_decision_notes| PlanSend {
            note,
            active_quotes,
            open_replies,
            attachments: 0,
            unsent_decision_notes,
        };
        for (send, route) in [
            (send("“a” why?", 1, 0, 0), PlanSendRoute::Replies),
            (send("“a” “b” ", 2, 0, 0), PlanSendRoute::NeedsNote),
            (send("also this", 0, 0, 0), PlanSendRoute::Default),
            (send("also this", 0, 1, 0), PlanSendRoute::HeldNote),
            (send("", 0, 1, 1), PlanSendRoute::HeldNote),
            (send("", 0, 1, 0), PlanSendRoute::Nothing),
        ] {
            assert_eq!(route_plan_send(send), route);
        }
    }

    #[test]
    fn groups_quotes_by_section() {
        let quotes = tracked(&[("a", Some("One")), ("b", Some("Two")), ("c", Some("One"))]);
        let groups: Vec<_> = group_plan_quotes(&quotes)
            .iter()
            .map(|g| (g.heading, g.quotes.len()))
            .collect();
        assert_eq!(groups, [(Some("One"), 2), (Some("Two"), 1)]);
    }

    #[test]
    fn finds_a_section_by_exact_or_normalized_heading() {
        let section = |id: &str, heading: &str| PlanSection {
            id: id.to_string(),
            slug: id.to_string(),
            level: 2,
            heading: heading.to_string(),
            body: String::new(),
        };
        let sections = [section("a", "1. Rollout"), section("b", "Rollout")];
        assert_eq!(find_plan_section_id(&sections, "Rollout"), Some("b"));
        assert_eq!(find_plan_section_id(&sections, "rollout"), Some("a"));
        assert_eq!(find_plan_section_id(&sections, "Gone"), None);
        assert_eq!(find_plan_section_id(&sections, ""), None);
    }

    #[test]
    fn the_status_line_says_what_updates_the_plan() {
        let open = [reply("r1"), reply("r2"), reply("r3")];
        assert_eq!(
            format_reply_status_line(&open, &open[0]),
            "The plan updates once all 3 replies are finished."
        );

        let one_applied = [with_status("r1", "applied"), reply("r2"), reply("r3")];
        assert_eq!(
            format_reply_status_line(&one_applied, &one_applied[1]),
            "1 change waiting. The plan updates once the last 2 replies are finished."
        );

        let last_open = [with_status("r1", "applied"), held_note("r2"), reply("r3")];
        assert_eq!(
            format_reply_status_line(&last_open, &last_open[2]),
            "2 changes waiting. Finishing this updates the plan."
        );

        let mut alone = [reply("r1")];
        assert_eq!(
            format_reply_status_line(&alone, &alone[0]),
            "Dismissing this leaves the plan as it is."
        );
        alone[0].proposed_change = Some(OrchPlanChange::default());
        assert_eq!(
            format_reply_status_line(&alone, &alone[0]),
            "Applying this updates the plan."
        );
    }

    #[test]
    fn counts_applied_replies_and_held_notes_as_waiting() {
        let replies = [
            reply("r1"),
            with_status("r2", "dismissed"),
            with_status("r3", "applied"),
            held_note("r4"),
        ];
        for (count, text) in [(2, ""), (3, "1 change waiting"), (4, "2 changes waiting")] {
            assert_eq!(format_changes_waiting(&replies[..count], "dec-1"), text);
        }
    }

    #[test]
    fn numbers_replies_without_held_notes() {
        let replies = [reply("r1"), held_note("r2"), reply("r3")];
        assert_eq!(
            plan_reply_position(&replies, &replies[2]),
            PlanReplyPosition { index: 2, total: 2 }
        );
    }

    #[test]
    fn a_reply_shows_its_most_pressing_state() {
        let mut current = OrchPlanReply {
            working: true,
            error: Some("x".to_string()),
            proposed_change: Some(OrchPlanChange::default()),
            messages: vec![OrchDecisionChatMessage {
                role: "assistant".to_string(),
                ..OrchDecisionChatMessage::default()
            }],
            ..reply("r1")
        };
        assert_eq!(plan_reply_state(&current), PlanReplyState::Working);
        current.working = false;
        assert_eq!(plan_reply_state(&current), PlanReplyState::Failed);
        current.error = None;
        assert_eq!(plan_reply_state(&current), PlanReplyState::Ready);
        current.proposed_change = None;
        assert_eq!(plan_reply_state(&current), PlanReplyState::Answered);
        current.messages.clear();
        assert_eq!(plan_reply_state(&current), PlanReplyState::Waiting);
    }

    #[test]
    fn goes_to_the_next_open_reply_of_the_plan_and_wraps() {
        let replies = [
            reply("r1"),
            with_status("r2", "dismissed"),
            reply("r3"),
            of_plan("dec-2", reply("r4")),
        ];
        assert_eq!(next_reply_after(&replies, &replies[0]), Some("r3"));
        assert_eq!(next_reply_after(&replies, &replies[2]), Some("r1"));
        let alone = [replies[0].clone(), replies[3].clone()];
        assert_eq!(next_reply_after(&alone, &alone[0]), None);
    }

    #[test]
    fn queued_feedback_keeps_every_entry_in_order() {
        let mut queued = None;
        for (content, attachments) in [
            ("Make it 7 days", vec![]),
            ("And say why", vec![file("a1")]),
            ("Thanks", vec![]),
        ] {
            let next = QueuedPlanFeedback {
                content: content.to_string(),
                attachments,
                error: None,
            };
            append_queued_feedback(&mut queued, next);
        }
        let queued = queued.unwrap();
        assert_eq!(queued.content, "Make it 7 days\nAnd say why\nThanks");
        assert_eq!(queued.attachments, [file("a1")]);
    }

    #[test]
    fn the_newer_copy_of_a_reply_wins() {
        let older = OrchPlanReply {
            working: true,
            ..updated("2026-01-01T00:00:00.100+00:00")
        };
        let newer = updated("2026-01-01T00:00:00.200+00:00");

        let mut replies = Vec::new();
        assert!(merge_plan_reply(&mut replies, older.clone()));
        assert_eq!(replies, from_ref(&older));
        assert!(merge_plan_reply(&mut replies, newer.clone()));
        assert_eq!(replies, from_ref(&newer));
        assert!(!merge_plan_reply(&mut replies, older.clone()));
        assert_eq!(replies, from_ref(&newer));

        replies.push(reply("r2"));
        merge_plan_reply_snapshot(&mut replies, [older.clone()]);
        assert_eq!(replies, from_ref(&newer));
        let mut replies = vec![older];
        merge_plan_reply_snapshot(&mut replies, [newer.clone()]);
        assert_eq!(replies, [newer]);
    }

    #[test]
    fn orders_timestamps_that_differ_below_a_millisecond() {
        let late = updated("2026-01-01T00:00:00.100900+00:00");
        let mut replies = vec![late.clone()];
        let early = updated("2026-01-01T00:00:00.100100+00:00");
        assert!(!merge_plan_reply(&mut replies, early));
        assert_eq!(replies, [late]);
    }

    fn carry_over_plans() -> (OrchDecision, OrchDecision) {
        let before = ["q1", "q2", "q3", "q4"].map(|id| question(id, &format!("Prompt {id}")));
        let mut replaced = question("n4", "Prompt q4");
        replaced.options = vec![option("other", "C", true)];
        let after = vec![
            question("n1", "Prompt q1"),
            question("n2", "Prompt q2"),
            question("n3", "Reworded"),
            replaced,
        ];
        (plan("dec-1", before.to_vec()), plan("dec-2", after))
    }

    fn carry_over_draft(before: &OrchDecision) -> PlanDraft {
        let answers = [
            ("q1", answer("q1-b", "", "unsent")),
            ("q2", answer(PLAN_OTHER_OPTION_ID, "my way", "")),
            ("q3", answer("q3-b", "", "lost")),
            ("q4", answer("q4-b", "", "lost")),
        ];
        PlanDraft {
            note: "still thinking".to_string(),
            step_index: 3,
            visited_max_step: 4,
            answers: answers.map(|(id, a)| (id.to_string(), a)).into(),
            ..create_plan_draft(before)
        }
    }

    #[test]
    fn a_new_version_keeps_answers_to_unchanged_questions() {
        let (before, after) = carry_over_plans();
        let next = carry_over_plan_draft(&before, &carry_over_draft(&before), &after);
        assert_eq!(next.note, "still thinking");
        assert_eq!((next.step_index, next.visited_max_step), (0, 0));
        assert_eq!(next.answers["n1"], answer("n1-b", "", "unsent"));
        assert_eq!(next.answers["n2"].custom_text, "my way");
        assert_eq!(next.answers["n3"], answer("n3-a", "", ""));
        assert_eq!(next.answers["n4"].option_id, "other");
    }

    #[test]
    fn a_new_version_does_not_offer_a_sent_note_again() {
        let (before, after) = carry_over_plans();
        let mut draft = carry_over_draft(&before);
        mark_decision_notes_sent(&plan_questions(&before), &mut draft);
        let next = carry_over_plan_draft(&before, &draft, &after);
        assert_eq!(next.answers["n1"].note, "");
        assert_eq!(next.answers["n2"].custom_text, "my way");
        let unsent = unsent_decision_notes(&plan_questions(&after), &next, &HashMap::new());
        assert!(unsent.is_empty());
    }

    #[test]
    fn a_held_note_lists_only_the_decisions_written_on() {
        let (before, _) = carry_over_plans();
        let mut draft = carry_over_draft(&before);
        draft
            .answers
            .insert("q5".to_string(), answer("q1-a", "", ""));
        let questions = [question("q1", "Prompt q1"), question("q5", "Prompt q5")];
        let none = HashMap::new();
        assert_eq!(
            format_held_plan_note(
                &[&questions[0], &questions[1]],
                &draft,
                "and this",
                &none,
                &HashMap::new()
            ),
            "Decision notes:\n1. Prompt q1\n   Answer: B\n   Note: unsent\n\nand this"
        );
    }

    fn file_plans() -> (OrchDecision, OrchDecision) {
        let questions = vec![question("q1", "Prompt q1"), question("q2", "Prompt q2")];
        let kept = OrchDecisionQuestion {
            id: "n2".to_string(),
            ..questions[1].clone()
        };
        (
            plan("dec-1", questions),
            plan("dec-2", vec![kept, question("n1", "Reworded")]),
        )
    }

    fn files_on(question_id: &str, ids: &[&str]) -> FilesByQuestion {
        let files = ids.iter().map(|id| file(id)).collect();
        HashMap::from([(question_id.to_string(), files)])
    }

    #[test]
    fn a_file_alone_is_an_unsent_note_until_it_is_sent() {
        let (before, _) = file_plans();
        let questions = plan_questions(&before);
        let mut draft = create_plan_draft(&before);
        let one = files_on("q2", &["att-1"]);
        assert_eq!(
            unsent_decision_notes(&questions, &draft, &one),
            [questions[1]]
        );
        assert_eq!(
            format_held_plan_note(&questions, &draft, "", &HashMap::new(), &one),
            "Decision notes:\n2. Prompt q2\n   Answer: A\n   Files: shot.png (att-1.png)"
        );

        mark_decision_files_sent(&questions, &mut draft, &one);
        assert!(unsent_decision_notes(&questions, &draft, &one).is_empty());
        let two = files_on("q2", &["att-1", "att-2"]);
        assert_eq!(unsent_decision_notes(&questions, &draft, &two).len(), 1);
    }

    #[test]
    fn sent_files_of_a_custom_answer_stay_sent_in_the_next_version() {
        let (before, after) = file_plans();
        let mut draft = create_plan_draft(&before);
        let files = files_on("q2", &["att-1"]);
        mark_decision_files_sent(&plan_questions(&before), &mut draft, &files);
        draft
            .answers
            .insert("q2".to_string(), answer(PLAN_OTHER_OPTION_ID, "", ""));
        let next = carry_over_plan_draft(&before, &draft, &after);
        assert_eq!(
            next.sent_files,
            HashMap::from([("n2".to_string(), vec!["att-1".to_string()])])
        );
        let moved = files_on("n2", &["att-1"]);
        assert!(unsent_decision_notes(&plan_questions(&after), &next, &moved).is_empty());
    }

    #[test]
    fn waiting_files_move_with_the_note_and_unchanged_questions() {
        let (before, after) = file_plans();
        let file_move = |from: &str, to: &str| PlanFileMove {
            from: from.to_string(),
            to: to.to_string(),
        };
        assert_eq!(
            plan_file_moves(&before, &after),
            [
                file_move("orch-dec:dec-1", "orch-dec:dec-2"),
                file_move("orch-dec:dec-1:q2", "orch-dec:dec-2:n2")
            ]
        );
    }

    #[test]
    fn lists_finished_replies_of_the_plan_before_this_one() {
        let created = |id: &str, created_at: &str| OrchDecision {
            created_at: created_at.to_string(),
            ..plan(id, vec![])
        };
        let mut standalone = created("mid", "2026-01-02T12:00:00Z");
        standalone.kind = "decision".to_string();
        let mut elsewhere = created("elsewhere", "2026-01-02T12:00:00Z");
        elsewhere.task_id = "task-2".to_string();
        let decisions = [
            created("dec-3", "2026-01-03T00:00:00Z"),
            created("dec-2", "2026-01-02T00:00:00Z"),
            created("dec-1", "2026-01-01T00:00:00Z"),
            standalone,
            elsewhere,
        ];
        let replies = [
            reply("r1"),
            of_plan("dec-2", with_status("r2", "applied")),
            of_plan("dec-2", with_status("r3", "dismissed")),
            of_plan("dec-2", held_note("r4")),
            of_plan("elsewhere", with_status("r5", "applied")),
        ];
        let found: Vec<_> = find_previous_plan_replies(&decisions, &replies, &decisions[0])
            .iter()
            .map(|reply| reply.id.as_str())
            .collect();
        assert_eq!(found, ["r2", "r3", "r4"]);
        assert!(find_previous_plan_replies(&decisions, &replies, &decisions[2]).is_empty());
    }
}
