use super::card_artifacts::visible_card_artifacts;
use super::inline_quote::has_note_commentary;
use super::markdown_text::{strip_markdown, strip_status_refs};
use super::text::{
    collapse_and_trim, ellipsize_at_word, heading, heading_marker, is_blank, is_rule,
    list_marker_len, non_empty, normalize_newlines, strip_prefix_ignore_ascii_case, trim,
    trim_start, utf16_len, utf16_prefix, FenceLine, FenceTracker,
};
use roger_protocol::{Attachment, OrchArtifact, OrchDecision, OrchDecisionQuestion, OrchTask};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub const PLAN_OTHER_OPTION_ID: &str = "__other__";
pub const UNANCHORED_SECTION_ID: &str = "__unanchored__";
pub const SECTION_PREVIEW_MAX: usize = 180;
pub const DEFAULT_STAGE2_BUILD_AGENT: &str = "claude";
pub const DEFAULT_STAGE2_BUILD_MODEL: &str = "opus-orchestrator-high";
/// Whether approving a plan switches to the build model unless the user turns it off.
pub const DEFAULT_USE_BUILD_MODEL: bool = true;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    Approve,
    Revise,
}

impl PlanAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Revise => "revise",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanAnswer {
    pub option_id: String,
    pub custom_text: String,
    pub note: String,
}

impl PlanAnswer {
    pub fn is_custom(&self) -> bool {
        self.option_id == PLAN_OTHER_OPTION_ID
    }
}

pub type PlanAnswers = HashMap<String, PlanAnswer>;
pub type FilesByQuestion = HashMap<String, Vec<Attachment>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSection {
    pub id: String,
    pub slug: String,
    pub level: usize,
    pub heading: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanStepKind<'a> {
    Plan,
    Decision {
        question_index: usize,
        question: &'a OrchDecisionQuestion,
    },
    Approve,
}

/// One step of a Plan Card; its index is its place in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanStep<'a> {
    pub kind: PlanStepKind<'a>,
    pub label: Cow<'static, str>,
}

pub fn is_plan_decision(decision: &OrchDecision) -> bool {
    decision.kind == "plan"
}

pub fn plan_questions(decision: &OrchDecision) -> Vec<&OrchDecisionQuestion> {
    if !is_plan_decision(decision) {
        return Vec::new();
    }
    decision
        .questions
        .iter()
        .filter(|question| !is_blank(&question.prompt))
        .collect()
}

fn has_text(text: Option<&str>) -> bool {
    text.is_some_and(|text| !is_blank(text))
}

/// The plan document among a card's artifacts: the first `spec`, else the first `doc`.
pub fn pick_primary_plan_artifact<'a>(
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
) -> Option<&'a OrchArtifact> {
    let mut doc = None;
    for artifact in artifacts {
        if !has_text(artifact.content.as_deref()) && !has_text(artifact.path.as_deref()) {
            continue;
        }
        match artifact.kind.as_str() {
            "spec" => return Some(artifact),
            "doc" => doc = doc.or(Some(artifact)),
            _ => {}
        }
    }
    doc
}

/// Inline content, or the file loaded for an artifact that only has a path.
pub fn plan_document_text<'a>(
    artifact: Option<&'a OrchArtifact>,
    loaded_text: &'a HashMap<String, String>,
) -> &'a str {
    let Some(artifact) = artifact else {
        return "";
    };
    match artifact.content.as_deref().filter(|text| !is_blank(text)) {
        Some(content) => content,
        None => loaded_text.get(&artifact.id).map_or("", String::as_str),
    }
}

/// Whether a finished thread only read code and left something to plan from.
pub fn is_read_only_audit_task(task: &OrchTask, artifacts: &[OrchArtifact]) -> bool {
    if task.changed_code || has_text(task.worktree_path.as_deref()) {
        return false;
    }
    !task.suggested_actions.is_empty()
        || artifacts
            .iter()
            .any(|a| matches!(a.kind.as_str(), "doc" | "spec" | "mermaid"))
}

// --- Headings --------------------------------------------------------------------

fn strip_hashes(text: &str) -> &str {
    let rest = text.trim_start_matches('#');
    if rest.len() < text.len() {
        trim_start(rest)
    } else {
        text
    }
}

/// Drops a leading `1.`, `2)`, `3.1:` or `1.2 ` (up to its last dot) section number.
fn strip_section_number(text: &str) -> &str {
    let digits = |at: usize| {
        text.as_bytes()[at..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
    };
    let mut end = digits(0).count();
    if end == 0 {
        return text;
    }
    let mut last_dot = None;
    while text[end..].starts_with('.') {
        let len = digits(end + 1).count();
        if len == 0 {
            break;
        }
        last_dot = Some(end);
        end += 1 + len;
    }
    let separator = if text[end..].starts_with([')', '.', ':', '-']) {
        Some(end)
    } else {
        last_dot
    };
    separator.map_or(text, |at| trim_start(&text[at + 1..]))
}

fn is_markup(c: char) -> bool {
    matches!(c, '*' | '_' | '`' | '~')
}

/// Joins the runs of characters `keep` accepts with single spaces, ignoring inline markup.
fn join_words(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars().filter(|c| !is_markup(*c)) {
        if keep(c) {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

pub fn normalize_plan_heading(raw: &str) -> String {
    let lower = raw.to_lowercase();
    join_words(strip_section_number(strip_hashes(&lower)), |c| {
        c.is_ascii_lowercase() || c.is_ascii_digit()
    })
}

pub fn slugify_plan_heading(raw: &str, fallback_index: usize) -> String {
    let mut slug = normalize_plan_heading(raw).replace(' ', "-");
    if slug.is_empty() {
        return format!("section-{}", fallback_index + 1);
    }
    slug.truncate(64);
    slug
}

fn normalize_title(raw: &str) -> String {
    let title: String = strip_hashes(trim(raw))
        .chars()
        .filter(|c| !is_markup(*c))
        .collect();
    let without_prefix = strip_prefix_ignore_ascii_case(&title, "plan")
        .and_then(|rest| trim_start(rest).strip_prefix([':', '-', '–', '—']))
        .unwrap_or(&title);
    join_words(&without_prefix.to_lowercase(), char::is_alphanumeric)
}

/// Drops the document's leading `#` title when the card header already shows it: when it matches
/// `header_title`, or is the only `#` heading.
pub fn strip_redundant_plan_h1<'a>(markdown: &'a str, header_title: Option<&str>) -> Cow<'a, str> {
    let header = header_title.map(normalize_title).unwrap_or_default();
    if header.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let text = normalize_newlines(markdown);
    let lines: Vec<&str> = text.split('\n').collect();
    let title = lines
        .iter()
        .position(|line| !is_blank(line))
        .and_then(|at| heading(lines[at], 1).map(|(_, title)| (at, title)));
    let Some((at, title)) = title else {
        return Cow::Borrowed(markdown);
    };

    let has_another_h1 = || {
        let mut fences = FenceTracker::default();
        lines[at + 1..].iter().any(|line| {
            fences.step(trim(line)) == FenceLine::Outside
                && heading_marker(line, 1).is_some_and(|(_, rest)| rest.chars().count() >= 2)
        })
    };
    if normalize_title(title) != header && has_another_h1() {
        return Cow::Borrowed(markdown);
    }

    let skip_blank = |from: usize| {
        let blank = lines[from..].iter().take_while(|line| is_blank(line));
        from + blank.count()
    };
    let mut next = skip_blank(at + 1);
    if lines.get(next).is_some_and(|line| is_rule(trim(line))) {
        next = skip_blank(next + 1);
    }
    Cow::Owned(lines[next..].join("\n"))
}

// --- Sections --------------------------------------------------------------------

struct RawSection<'a> {
    level: usize,
    heading: &'a str,
    lines: Vec<&'a str>,
}

/// Splits a plan into sections at its `#`, `##` and `###` headings outside code fences.
/// `header_title` is the title the card already shows; see [`strip_redundant_plan_h1`].
pub fn parse_plan_sections(markdown: &str, header_title: Option<&str>) -> Vec<PlanSection> {
    let markdown = strip_redundant_plan_h1(markdown, header_title);
    let text = normalize_newlines(&markdown);
    let mut sections: Vec<RawSection<'_>> = Vec::new();
    let mut fences = FenceTracker::default();

    for line in text.split('\n') {
        let outside = fences.step(trim(line)) == FenceLine::Outside;
        if let Some((level, title)) = heading(line, 3).filter(|_| outside) {
            // why: nothing above the title banner has any text, so it is not a section of its own.
            if level == 1
                && sections.len() == 1
                && sections[0].lines.iter().all(|line| is_blank(line))
            {
                sections.clear();
            }
            sections.push(RawSection {
                level,
                heading: title,
                lines: Vec::new(),
            });
            continue;
        }
        if sections.is_empty() {
            sections.push(RawSection {
                level: 0,
                heading: "",
                lines: Vec::new(),
            });
        }
        if let Some(section) = sections.last_mut() {
            section.lines.push(line);
        }
    }

    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(sections.len());
    for (index, section) in sections.into_iter().enumerate() {
        let joined = section.lines.join("\n");
        let body = trim(&joined);
        if section.heading.is_empty() && body.is_empty() {
            continue;
        }
        let base = if section.heading.is_empty() {
            "overview".to_string()
        } else {
            slugify_plan_heading(section.heading, index)
        };
        let count = seen.entry(base.clone()).or_default();
        *count += 1;
        let slug = if *count == 1 {
            base
        } else {
            format!("{base}-{count}")
        };
        out.push(PlanSection {
            id: format!("plan-sec-{slug}"),
            slug,
            level: if section.level == 0 { 2 } else { section.level },
            heading: non_empty(Some(section.heading))
                .unwrap_or("Overview")
                .to_string(),
            body: body.to_string(),
        });
    }
    out
}

const STOP_WORDS: [&str; 22] = [
    "the", "and", "for", "with", "that", "this", "from", "should", "would", "could", "into",
    "when", "where", "what", "which", "how", "your", "have", "will", "plan", "section", "option",
];

fn significant_tokens(raw: &str) -> HashSet<String> {
    normalize_plan_heading(raw)
        .split(' ')
        .filter(|word| word.len() >= 3 && !STOP_WORDS.contains(word))
        .map(str::to_string)
        .collect()
}

struct SectionIndex<'a> {
    id: &'a str,
    heading: String,
    heading_tokens: HashSet<String>,
    body_tokens: HashSet<String>,
}

impl SectionIndex<'_> {
    fn score(&self, query: &HashSet<String>) -> f64 {
        query
            .iter()
            .map(|token| {
                if self.heading_tokens.contains(token) {
                    2.0
                } else if self.body_tokens.contains(token) {
                    0.75
                } else {
                    0.0
                }
            })
            .sum()
    }
}

fn anchor_question<'a>(sections: &[SectionIndex<'a>], question: &OrchDecisionQuestion) -> &'a str {
    let target = non_empty(question.section_heading.as_deref().map(trim));
    if let Some(target) = target.map(normalize_plan_heading).filter(|t| !t.is_empty()) {
        let named = || sections.iter().filter(|s| !s.heading.is_empty());
        let found = named().find(|s| s.heading == target).or_else(|| {
            named().find(|s| s.heading.contains(&target) || target.contains(&s.heading))
        });
        if let Some(section) = found {
            return section.id;
        }
    }

    let query = significant_tokens(target.unwrap_or(&question.prompt));
    let mut best = (0.0, UNANCHORED_SECTION_ID);
    for section in sections {
        let score = section.score(&query);
        if score > best.0 {
            best = (score, section.id);
        }
    }
    if best.0 >= 2.0 {
        best.1
    } else {
        UNANCHORED_SECTION_ID
    }
}

/// The section each question belongs to, or [`UNANCHORED_SECTION_ID`], by question id.
pub fn anchor_questions_to_sections<'a>(
    sections: &'a [PlanSection],
    questions: &[&OrchDecisionQuestion],
) -> HashMap<String, &'a str> {
    let index: Vec<SectionIndex<'a>> = sections
        .iter()
        .map(|section| SectionIndex {
            id: &section.id,
            heading: normalize_plan_heading(&section.heading),
            heading_tokens: significant_tokens(&section.heading),
            body_tokens: significant_tokens(&format!(
                "{} {}",
                section.heading,
                utf16_prefix(&section.body, 600)
            )),
        })
        .collect();
    questions
        .iter()
        .map(|question| (question.id.clone(), anchor_question(&index, question)))
        .collect()
}

/// One or two lines of plain text from a section, for its collapsed context bar.
pub fn extract_section_preview(markdown: &str, max_chars: usize) -> String {
    let text = strip_status_refs(markdown);
    let mut fences = FenceTracker::default();
    let mut joined = String::new();
    for line in normalize_newlines(&text).split('\n') {
        let line = trim(line);
        if fences.step(line) != FenceLine::Outside || line.is_empty() || is_rule(line) {
            continue;
        }
        let line = heading_marker(line, 6).map_or(line, |(_, rest)| trim_start(rest));
        let line = line.strip_prefix('>').map_or(line, trim_start);
        let line = &line[list_marker_len(line).unwrap_or(0)..];
        let prose = collapse_and_trim(&strip_markdown(line));
        if prose.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push_str(" · ");
        }
        joined.push_str(&prose);
        if utf16_len(&joined) >= max_chars + 40 {
            break;
        }
    }
    if utf16_len(&joined) <= max_chars {
        return joined;
    }
    let trailing = ['.', ',', ';', ':', '-', '·'];
    ellipsize_at_word(&joined, max_chars, max_chars, &trailing)
}

// --- Answers ---------------------------------------------------------------------

pub fn build_initial_plan_answers(questions: &[&OrchDecisionQuestion]) -> PlanAnswers {
    questions
        .iter()
        .map(|question| {
            let option = default_option(question).map_or(PLAN_OTHER_OPTION_ID, |o| o.id.as_str());
            let answer = PlanAnswer {
                option_id: option.to_string(),
                ..PlanAnswer::default()
            };
            (question.id.clone(), answer)
        })
        .collect()
}

fn default_option(question: &OrchDecisionQuestion) -> Option<&roger_protocol::OrchDecisionOption> {
    let options = &question.options;
    options.iter().find(|o| o.recommended).or(options.first())
}

pub fn settled_answer_label<'a>(
    question: &'a OrchDecisionQuestion,
    answer: Option<&'a PlanAnswer>,
    files: &[Attachment],
) -> &'a str {
    let Some(answer) = answer else {
        return default_option(question).map_or("Custom answer", |o| o.label.as_str());
    };
    let custom = non_empty(Some(trim(&answer.custom_text)));
    if answer.is_custom() {
        return custom.unwrap_or(if files.is_empty() {
            "Custom direction"
        } else {
            "See attached files"
        });
    }
    question
        .options
        .iter()
        .find(|o| o.id == answer.option_id)
        .map(|o| o.label.as_str())
        .or(custom)
        .unwrap_or("Custom direction")
}

pub fn is_question_step_valid(
    question: &OrchDecisionQuestion,
    answer: Option<&PlanAnswer>,
    files: &[Attachment],
) -> bool {
    match answer {
        None => !question.options.is_empty(),
        Some(answer) if answer.is_custom() => !is_blank(&answer.custom_text) || !files.is_empty(),
        Some(answer) => question.options.iter().any(|o| o.id == answer.option_id),
    }
}

pub fn format_revise_plan_label(queued_notes: usize) -> String {
    match queued_notes {
        0 => "Revise Plan".to_string(),
        1 => "Revise Plan (1 note)".to_string(),
        count => format!("Revise Plan ({count} notes)"),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RevisionDraft<'a> {
    pub has_stepper: bool,
    pub is_approve_step: bool,
    pub note: &'a str,
    pub ready_attachments: usize,
    pub queued_section_notes: usize,
}

/// Whether a revision has nothing to act on yet, so the composer should ask for a note first.
pub fn needs_revision_comment(draft: RevisionDraft<'_>) -> bool {
    draft.has_stepper
        && !draft.is_approve_step
        && draft.ready_attachments == 0
        && draft.queued_section_notes == 0
        && !has_note_commentary(draft.note)
}

/// Steps of a Plan Card: the document if there is one, a step per question, then Approve.
/// Empty without questions, as the card then needs no stepper.
pub fn build_plan_steps<'a>(
    has_plan_document: bool,
    questions: &[&'a OrchDecisionQuestion],
) -> Vec<PlanStep<'a>> {
    if questions.is_empty() {
        return Vec::new();
    }
    let plan = has_plan_document.then_some(PlanStep {
        kind: PlanStepKind::Plan,
        label: Cow::Borrowed("Plan"),
    });
    let decisions = questions
        .iter()
        .enumerate()
        .map(|(question_index, question)| PlanStep {
            kind: PlanStepKind::Decision {
                question_index,
                question,
            },
            label: Cow::Owned(format!("Decision {}", question_index + 1)),
        });
    let approve = PlanStep {
        kind: PlanStepKind::Approve,
        label: Cow::Borrowed("Approve"),
    };
    plan.into_iter().chain(decisions).chain([approve]).collect()
}

/// The steps a decision's card shows, for code outside the card that reads its current step.
pub fn build_plan_card_steps<'a>(
    decision: &'a OrchDecision,
    task_artifacts: &[OrchArtifact],
    decision_artifacts: &[OrchArtifact],
    loaded_text: &HashMap<String, String>,
) -> Vec<PlanStep<'a>> {
    let visible = visible_card_artifacts(task_artifacts, decision_artifacts, &decision.id);
    let artifact = pick_primary_plan_artifact(visible);
    // why: a file that has not been read yet counts, as the card shows it once it opens.
    let unread = artifact.is_some_and(|a| {
        non_empty(a.path.as_deref()).is_some() && !loaded_text.contains_key(&a.id)
    });
    build_plan_steps(
        unread || !is_blank(plan_document_text(artifact, loaded_text)),
        &plan_questions(decision),
    )
}

// --- Submission --------------------------------------------------------------------

// why: pasted images share a name, so only the stored name tells them apart.
pub fn format_files_line(files: &[Attachment]) -> String {
    let names: Vec<String> = files
        .iter()
        .map(|file| format!("{} ({})", file.original_name, file.filename))
        .collect();
    if names.is_empty() {
        return String::new();
    }
    format!("Files: {}", names.join(", "))
}

/// Lines describing the answer to the question at `index`.
pub(super) fn answer_lines(
    index: usize,
    question: &OrchDecisionQuestion,
    answer: Option<&PlanAnswer>,
    section_headings: &HashMap<String, String>,
    files: &[Attachment],
) -> Vec<String> {
    let heading = non_empty(section_headings.get(&question.id).map(String::as_str))
        .or_else(|| non_empty(question.section_heading.as_deref().map(trim)))
        .map(|heading| format!(" [Section: {heading}]"))
        .unwrap_or_default();
    let mut lines = vec![
        format!("{}. {}{heading}", index + 1, question.prompt),
        format!(
            "   Answer: {}",
            settled_answer_label(question, answer, files)
        ),
    ];
    let note = answer
        .filter(|answer| !answer.is_custom())
        .and_then(|answer| non_empty(Some(trim(&answer.note))));
    lines.extend(note.map(|note| format!("   Note: {note}")));
    if !files.is_empty() {
        lines.push(format!("   {}", format_files_line(files)));
    }
    lines
}

pub(super) fn files_for<'a>(files: &'a FilesByQuestion, question_id: &str) -> &'a [Attachment] {
    files.get(question_id).map_or(&[], Vec::as_slice)
}

#[derive(Debug, Clone, Copy)]
pub struct PlanSubmission<'a> {
    pub action: PlanAction,
    pub questions: &'a [&'a OrchDecisionQuestion],
    pub answers: &'a PlanAnswers,
    pub discourse: &'a str,
    /// The chosen option of a plan that has no questions.
    pub selected_option_label: Option<&'a str>,
    pub section_headings: &'a HashMap<String, String>,
    pub files: &'a FilesByQuestion,
}

pub fn format_plan_submission(submission: PlanSubmission<'_>) -> String {
    let revising = submission.action == PlanAction::Revise;
    let mut lines = Vec::new();
    if !submission.questions.is_empty() {
        lines.push("Settled decisions:".to_string());
        for (index, question) in submission.questions.iter().enumerate() {
            lines.extend(answer_lines(
                index,
                question,
                submission.answers.get(&question.id),
                submission.section_headings,
                files_for(submission.files, &question.id),
            ));
        }
    } else if let Some(label) = non_empty(submission.selected_option_label) {
        lines.push(label.to_string());
    }

    let discourse = trim(submission.discourse);
    if !discourse.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        let title = if revising {
            "Requested plan revisions:"
        } else {
            "Additional guidance:"
        };
        lines.extend([title.to_string(), discourse.to_string()]);
    }
    if lines.is_empty() {
        return if revising {
            "Please revise the plan."
        } else {
            "Approved plan — proceed to build."
        }
        .to_string();
    }
    lines.join("\n")
}

// --- Build model -------------------------------------------------------------------

/// The writer model of a lead-and-writer build team id.
fn build_team_writer(model: &str) -> Option<&str> {
    let id = trim(model);
    if let Some(effort) = strip_prefix_ignore_ascii_case(id, "opus-orchestrator") {
        let known = ["minimal", "low", "medium", "high", "xhigh", "max"];
        let is_effort = effort
            .strip_prefix('-')
            .is_some_and(|effort| known.iter().any(|k| k.eq_ignore_ascii_case(effort)));
        return (effort.is_empty() || is_effort).then_some("sonnet-high");
    }
    let team = strip_prefix_ignore_ascii_case(id, "orchestrator:")?;
    let (lead, writer) = team.split_once('+')?;
    let writer = trim(writer);
    (!is_blank(lead) && !writer.is_empty() && !writer.contains('+')).then_some(writer)
}

// why: Antigravity lists Claude models too, but every Claude model is run by Claude Code.
fn agent_for_model(model: &str) -> &'static str {
    let is_claude = model
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| {
            ["claude", "fable", "opus", "sonnet", "haiku"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(word))
        });
    if is_claude {
        "claude"
    } else {
        "agy"
    }
}

/// The model a plan is building with now, and the one approving it would switch to.
#[derive(Debug, Clone, Copy)]
pub struct BuildModelChoice<'a> {
    pub is_plan: bool,
    pub current_model: &'a str,
    pub current_agent_id: &'a str,
    /// Defaults to [`DEFAULT_STAGE2_BUILD_MODEL`]; empty never switches.
    pub target_model: Option<&'a str>,
    /// Defaults to [`DEFAULT_STAGE2_BUILD_AGENT`].
    pub target_agent_id: Option<&'a str>,
}

impl<'a> BuildModelChoice<'a> {
    fn switch_target(&self) -> Option<&'a str> {
        let target = trim(self.target_model.unwrap_or(DEFAULT_STAGE2_BUILD_MODEL));
        let differs = trim(self.current_model).to_lowercase() != target.to_lowercase();
        (self.is_plan && !target.is_empty() && differs).then_some(target)
    }
}

/// Whether to offer switching to the build model on approval.
pub fn can_offer_build_model(
    choice: BuildModelChoice<'_>,
    antigravity_available: bool,
    claude_available: bool,
) -> bool {
    let Some(target) = choice.switch_target() else {
        return false;
    };
    let current_agent = trim(choice.current_agent_id).to_lowercase();
    let available = |agent: &str| match agent {
        "agy" => antigravity_available || current_agent == "agy",
        "claude" => claude_available || current_agent == "claude",
        _ => true,
    };
    let target_agent = trim(choice.target_agent_id.unwrap_or(DEFAULT_STAGE2_BUILD_AGENT));
    available(&target_agent.to_lowercase())
        && build_team_writer(target).is_none_or(|writer| available(agent_for_model(writer)))
}

/// The model to submit with a plan's resolution; `None` keeps the one that planned it.
pub fn resolve_approval_build_model<'a>(
    choice: BuildModelChoice<'a>,
    action: PlanAction,
    use_build_model: bool,
) -> Option<&'a str> {
    choice
        .switch_target()
        .filter(|_| action == PlanAction::Approve && use_build_model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::OrchDecisionOption;

    const NEON_BUILD_MODEL: &str = "gemini-pro-orchestrator-neon";

    fn option(id: &str, label: &str, recommended: bool) -> OrchDecisionOption {
        OrchDecisionOption {
            id: id.to_string(),
            label: label.to_string(),
            description: None,
            recommended,
        }
    }

    fn question(id: &str, prompt: &str, options: Vec<OrchDecisionOption>) -> OrchDecisionQuestion {
        OrchDecisionQuestion {
            id: id.to_string(),
            prompt: prompt.to_string(),
            section_heading: None,
            options,
            allow_custom: true,
        }
    }

    fn in_section(mut question: OrchDecisionQuestion, heading: &str) -> OrchDecisionQuestion {
        question.section_heading = Some(heading.to_string());
        question
    }

    fn sample_questions() -> Vec<OrchDecisionQuestion> {
        vec![
            question(
                "skip_threshold",
                "When should a thread skip the Plan Card?",
                vec![
                    option("skip_trivial", "Skip trivial 1-file fixes", true),
                    option("always", "Always show a Plan Card", false),
                ],
            ),
            question(
                "badge",
                "Should Plan Cards show a distinct PLAN badge?",
                vec![
                    option("distinct", "Distinct PLAN badge", false),
                    option("same", "Reuse DECISION badge", true),
                ],
            ),
        ]
    }

    fn decision(kind: &str, questions: Vec<OrchDecisionQuestion>) -> OrchDecision {
        OrchDecision {
            id: "dec".to_string(),
            kind: kind.to_string(),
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

    fn artifact(id: &str, kind: &str, content: &str) -> OrchArtifact {
        OrchArtifact {
            id: id.to_string(),
            kind: kind.to_string(),
            content: Some(content.to_string()),
            created_at: "2026-12-20T10:00:00Z".to_string(),
            ..OrchArtifact::default()
        }
    }

    fn refs(questions: &[OrchDecisionQuestion]) -> Vec<&OrchDecisionQuestion> {
        questions.iter().collect()
    }

    fn submit(
        action: PlanAction,
        questions: &[OrchDecisionQuestion],
        answers: &PlanAnswers,
        discourse: &str,
        files: &FilesByQuestion,
    ) -> String {
        format_plan_submission(PlanSubmission {
            action,
            questions: &refs(questions),
            answers,
            discourse,
            selected_option_label: None,
            section_headings: &HashMap::new(),
            files,
        })
    }

    fn headings(sections: &[PlanSection]) -> Vec<&str> {
        sections.iter().map(|s| s.heading.as_str()).collect()
    }

    #[test]
    fn tells_plans_from_standalone_decisions() {
        assert!(is_plan_decision(&decision("plan", vec![])));
        assert!(!is_plan_decision(&decision("decision", vec![])));
        assert!(!is_plan_decision(&decision("", vec![])));
    }

    #[test]
    fn questions_come_from_plans_only_and_skip_blank_prompts() {
        assert!(plan_questions(&decision("decision", sample_questions())).is_empty());

        let mut questions = sample_questions();
        questions.push(question("blank", "   ", vec![]));
        let plan = decision("plan", questions);
        let kept: Vec<_> = plan_questions(&plan).iter().map(|q| &q.id).collect();
        assert_eq!(kept, ["skip_threshold", "badge"]);
    }

    #[test]
    fn initial_answers_use_the_recommended_option_or_a_custom_one() {
        let mut questions = sample_questions();
        questions.push(question("freeform", "Any deployment notes?", vec![]));
        let answers = build_initial_plan_answers(&refs(&questions));
        assert_eq!(answers["skip_threshold"].option_id, "skip_trivial");
        assert_eq!(answers["badge"].option_id, "same");
        assert_eq!(answers["freeform"].option_id, PLAN_OTHER_OPTION_ID);
    }

    #[test]
    fn validates_answers_and_labels_them() {
        let q = &sample_questions()[0];
        let valid = |a: PlanAnswer| is_question_step_valid(q, Some(&a), &[]);
        assert!(valid(answer("skip_trivial", "", "")));
        assert!(!valid(answer("gone", "", "")));
        assert!(!valid(answer(PLAN_OTHER_OPTION_ID, "   ", "")));
        assert!(valid(answer(
            PLAN_OTHER_OPTION_ID,
            "Skip only doc edits",
            ""
        )));
        assert!(is_question_step_valid(q, None, &[]));

        let always = answer("always", "", "");
        assert_eq!(
            settled_answer_label(q, Some(&always), &[]),
            "Always show a Plan Card"
        );
        let custom = answer(PLAN_OTHER_OPTION_ID, "Skip only doc edits", "");
        assert_eq!(
            settled_answer_label(q, Some(&custom), &[]),
            "Skip only doc edits"
        );
        assert_eq!(
            settled_answer_label(q, None, &[]),
            "Skip trivial 1-file fixes"
        );
    }

    #[test]
    fn a_custom_answer_made_only_of_files_is_valid_and_listed() {
        let questions = vec![sample_questions().remove(0)];
        let q = &questions[0];
        let entry = answer(PLAN_OTHER_OPTION_ID, " ", "");
        let files = [file("att-1")];
        assert!(is_question_step_valid(q, Some(&entry), &files));
        assert_eq!(
            settled_answer_label(q, Some(&entry), &files),
            "See attached files"
        );
        assert_eq!(
            submit(
                PlanAction::Approve,
                &questions,
                &HashMap::from([(q.id.clone(), entry.clone())]),
                "",
                &HashMap::from([(q.id.clone(), files.to_vec())])
            ),
            format!(
                "Settled decisions:\n1. {}\n   Answer: See attached files\n   Files: shot.png (att-1.png)",
                q.prompt
            )
        );
    }

    #[test]
    fn approval_lists_each_file_under_its_decision() {
        let keep = || vec![option("a", "Keep", true)];
        let questions = [
            question("q1", "First?", keep()),
            question("q2", "Second?", keep()),
        ];
        let answers = HashMap::from([
            ("q1".to_string(), answer(PLAN_OTHER_OPTION_ID, "", "")),
            ("q2".to_string(), answer("a", "", "")),
        ]);
        let files = HashMap::from([
            ("q1".to_string(), vec![file("approved-1")]),
            ("q2".to_string(), vec![file("approved-2")]),
        ]);
        assert_eq!(
            submit(PlanAction::Approve, &questions, &answers, "", &files),
            "Settled decisions:\n1. First?\n   Answer: See attached files\n   Files: shot.png (approved-1.png)\n2. Second?\n   Answer: Keep\n   Files: shot.png (approved-2.png)"
        );
    }

    #[test]
    fn formats_decisions_and_discourse_for_both_actions() {
        let questions = sample_questions();
        let mut answers = build_initial_plan_answers(&refs(&questions));
        answers.get_mut("skip_threshold").unwrap().note = "Except migrations".to_string();
        let none = FilesByQuestion::new();

        let decisions = "Settled decisions:\n1. When should a thread skip the Plan Card?\n   Answer: Skip trivial 1-file fixes\n   Note: Except migrations\n2. Should Plan Cards show a distinct PLAN badge?\n   Answer: Reuse DECISION badge\n\n";
        assert_eq!(
            submit(
                PlanAction::Approve,
                &questions,
                &answers,
                "Ship with unit tests.",
                &none
            ),
            format!("{decisions}Additional guidance:\nShip with unit tests.")
        );
        assert_eq!(
            submit(
                PlanAction::Revise,
                &questions,
                &answers,
                "Add a section on error handling.",
                &none
            ),
            format!("{decisions}Requested plan revisions:\nAdd a section on error handling.")
        );
    }

    #[test]
    fn formats_a_submission_without_questions() {
        let (answers, none) = (PlanAnswers::new(), FilesByQuestion::new());
        assert_eq!(
            submit(PlanAction::Approve, &[], &answers, " ", &none),
            "Approved plan — proceed to build."
        );
        assert_eq!(
            submit(PlanAction::Revise, &[], &answers, "", &none),
            "Please revise the plan."
        );
    }

    #[test]
    fn section_headings_are_added_to_their_question() {
        let questions = [in_section(
            question(
                "q1",
                "Alias strategy?",
                vec![option("static", "Static map", true)],
            ),
            "1. Unit-Family Normalization",
        )];
        let answers = HashMap::from([(
            "q1".to_string(),
            answer("static", "", "Preserve display casing for kB/s"),
        )]);
        let formatted = format_plan_submission(PlanSubmission {
            action: PlanAction::Revise,
            questions: &refs(&questions),
            answers: &answers,
            discourse: "",
            selected_option_label: None,
            section_headings: &HashMap::from([(
                "q1".to_string(),
                "1. Unit-Family Normalization".to_string(),
            )]),
            files: &HashMap::new(),
        });
        assert!(formatted.contains("[Section: 1. Unit-Family Normalization]"));
        assert!(formatted.contains("Note: Preserve display casing for kB/s"));
    }

    fn choice<'a>(
        current: (&'a str, &'a str),
        target: Option<(&'a str, &'a str)>,
    ) -> BuildModelChoice<'a> {
        BuildModelChoice {
            is_plan: true,
            current_model: current.0,
            current_agent_id: current.1,
            target_model: target.map(|(model, _)| model),
            target_agent_id: target.map(|(_, agent)| agent),
        }
    }

    const NEON_HIGH: (&str, &str) = ("gemini-4-neon-high", "agy");
    const OPUS_HIGH: (&str, &str) = ("claude-opus-5-6-high", "claude");
    const NEON_TARGET: Option<(&str, &str)> = Some((NEON_BUILD_MODEL, "agy"));

    #[test]
    fn offers_the_build_model_only_on_eligible_plans() {
        assert!(can_offer_build_model(choice(NEON_HIGH, None), true, true));
        let standalone = BuildModelChoice {
            is_plan: false,
            ..choice(NEON_HIGH, None)
        };
        assert!(!can_offer_build_model(standalone, true, true));
        let already_on_it = choice((DEFAULT_STAGE2_BUILD_MODEL, "claude"), None);
        assert!(!can_offer_build_model(already_on_it, true, true));
        assert!(!can_offer_build_model(
            choice(OPUS_HIGH, NEON_TARGET),
            false,
            true
        ));
        assert!(!can_offer_build_model(
            choice(NEON_HIGH, Some(("sonnet-high", "claude"))),
            true,
            false
        ));
    }

    #[test]
    fn a_build_team_needs_its_writers_provider_too() {
        let team = Some(("orchestrator:opus-high+gemini-4-neon-high", "claude"));
        assert!(!can_offer_build_model(choice(OPUS_HIGH, team), false, true));
        assert!(can_offer_build_model(choice(OPUS_HIGH, team), true, true));
        assert_eq!(
            build_team_writer("Opus-Orchestrator-XHigh"),
            Some("sonnet-high")
        );
        assert_eq!(build_team_writer("opus-orchestrator-huge"), None);
        assert_eq!(build_team_writer("orchestrator:a+b+c"), None);
        assert_eq!(build_team_writer("orchestrator:+b"), None);
    }

    #[test]
    fn resolves_the_build_model_on_approval_only() {
        let opus = ("opus-high", "claude");
        let approve = |choice, on| resolve_approval_build_model(choice, PlanAction::Approve, on);
        assert_eq!(
            approve(choice(opus, None), DEFAULT_USE_BUILD_MODEL),
            Some("opus-orchestrator-high")
        );
        assert_eq!(
            approve(choice(NEON_HIGH, NEON_TARGET), DEFAULT_USE_BUILD_MODEL),
            Some(NEON_BUILD_MODEL)
        );
        assert_eq!(approve(choice(opus, None), false), None);

        let ineligible = choice(OPUS_HIGH, NEON_TARGET);
        let offered = can_offer_build_model(ineligible, false, true);
        assert_eq!(
            approve(ineligible, offered && DEFAULT_USE_BUILD_MODEL),
            None
        );
        assert_eq!(
            resolve_approval_build_model(choice(opus, None), PlanAction::Revise, true),
            None
        );
        assert_eq!(
            approve(choice((DEFAULT_STAGE2_BUILD_MODEL, "claude"), None), true),
            None
        );
    }

    #[test]
    fn parses_headings_but_not_comments_in_code_fences() {
        let sections = parse_plan_sections(
            "# Implementation Plan\n\nHigh-level overview.\n\n## 1. Unit Normalization\nMap aliases cleanly.\n```bash\n# Not a heading inside fence\necho ok\n```\n\n## 2. Icon Refresh\nAlign viewBoxes.",
            None,
        );
        assert_eq!(
            headings(&sections),
            [
                "Implementation Plan",
                "1. Unit Normalization",
                "2. Icon Refresh"
            ]
        );
        assert!(sections[1].body.contains("# Not a heading inside fence"));
        assert_eq!(sections[1].id, "plan-sec-unit-normalization");
    }

    #[test]
    fn repeated_and_symbol_only_headings_get_unique_slugs() {
        let sections = parse_plan_sections("Intro.\r\n## Same\r\n## Same\r\n## 日本", None);
        let slugs: Vec<_> = sections.iter().map(|s| s.slug.as_str()).collect();
        assert_eq!(slugs, ["overview", "same", "same-2", "section-4"]);
    }

    const HEADER: &str = "Plan: Linear Feature Parity in Orchestrator";

    #[test]
    fn strips_a_leading_h1_that_matches_the_header() {
        let sections = parse_plan_sections(
            "# Plan: Linear Feature Parity in Orchestrator\n\n## Parity Audit: Chat vs Orchestrator\nInspecting normal Chats against the Orchestrator reveals the exact gap.\n\n## Launcher Pill UX & Picker Entry Point\nAdd the Linear picker entry point.",
            Some(HEADER),
        );
        assert_eq!(
            headings(&sections),
            [
                "Parity Audit: Chat vs Orchestrator",
                "Launcher Pill UX & Picker Entry Point"
            ]
        );
        assert!(sections[0].body.contains("Inspecting normal Chats"));
    }

    #[test]
    fn matches_the_h1_across_prefix_case_and_punctuation() {
        assert_eq!(
            strip_redundant_plan_h1(
                "\n#   LINEAR Feature Parity in Orchestrator!  \n\n---\n\n## Parity Audit\nAudit details.",
                Some(HEADER)
            ),
            "## Parity Audit\nAudit details."
        );

        let sections = parse_plan_sections(
            "# Plan — Linear Feature Parity in Orchestrator\n\nIntro summary paragraph.\n\n## Parity Audit\nAudit details.",
            Some("Linear Feature Parity in Orchestrator"),
        );
        assert_eq!(headings(&sections), ["Overview", "Parity Audit"]);
        assert_eq!(sections[0].body, "Intro summary paragraph.");
    }

    #[test]
    fn strips_a_single_h1_banner_with_other_wording() {
        let sections = parse_plan_sections(
            "# Linear Parity Architecture Spec\n\n## 1. Shared Controller\n```bash\n# bash comment inside fence is not an H1\nbun test\n```\n\n## 2. Backend Context Forwarding\nForward attached Linear chips.",
            Some(HEADER),
        );
        assert_eq!(
            headings(&sections),
            ["1. Shared Controller", "2. Backend Context Forwarding"]
        );
        assert!(sections[0]
            .body
            .contains("# bash comment inside fence is not an H1"));
    }

    #[test]
    fn keeps_several_h1_sections_and_a_leading_h2() {
        let sections = parse_plan_sections(
            "# Backend Changes\nUpdate routes.rs.\n\n# Frontend Changes\nUpdate OrchestratorView.svelte.",
            Some("Plan: Full Stack Parity"),
        );
        assert_eq!(headings(&sections), ["Backend Changes", "Frontend Changes"]);

        let sections = parse_plan_sections(
            "## Linear Feature Parity in Orchestrator\nAlready a level-2 subheading.\n\n## Next Steps\nRun tests.",
            Some(HEADER),
        );
        assert_eq!(
            headings(&sections),
            ["Linear Feature Parity in Orchestrator", "Next Steps"]
        );
    }

    #[test]
    fn anchors_questions_by_heading_prompt_overlap_or_not_at_all() {
        let sections = parse_plan_sections(
            "## 1. Unit-Family Normalization\nMap 14 legacy unit aliases into canonical keys.\n\n## 2. Icon Refresh Scope\nRefresh misaligned 16x16 SVG viewBoxes.\n\n## 3. Rollout Plan\nShip behind feature flag.",
            None,
        );
        let questions = [
            in_section(
                question("q1", "Which alias strategy?", vec![]),
                "Unit-Family Normalization",
            ),
            in_section(
                question("q2", "Which icons should be refreshed?", vec![]),
                "Icon Refresh",
            ),
            question("q3", "Should rollout use a feature flag?", vec![]),
            question("q4", "Pick a favorite color?", vec![]),
        ];
        let anchors = anchor_questions_to_sections(&sections, &refs(&questions));
        assert_eq!(anchors["q1"], sections[0].id);
        assert_eq!(anchors["q2"], sections[1].id);
        assert_eq!(anchors["q3"], sections[2].id);
        assert_eq!(anchors["q4"], UNANCHORED_SECTION_ID);

        let without = anchor_questions_to_sections(&[], &refs(&questions));
        assert_eq!(without["q1"], UNANCHORED_SECTION_ID);
    }

    #[test]
    fn normalizes_section_numbers() {
        for (raw, normalized) in [
            (
                "## 1. Unit-Family *Normalization*",
                "unit family normalization",
            ),
            ("3.1: Rollout", "rollout"),
            ("1.2 Rollout", "2 rollout"),
            ("2026 goals", "2026 goals"),
            ("snake_case", "snakecase"),
        ] {
            assert_eq!(normalize_plan_heading(raw), normalized);
        }
    }

    #[test]
    fn detects_read_only_audits_and_picks_the_spec() {
        let audit = OrchTask::default();
        let build = OrchTask {
            worktree_path: Some("/tmp/wt/foo".to_string()),
            ..OrchTask::default()
        };
        let artifacts = [
            artifact("a1", "doc", "# Audit"),
            artifact("a2", "spec", "# Plan"),
        ];
        assert!(is_read_only_audit_task(&audit, &artifacts[..1]));
        assert!(!is_read_only_audit_task(&audit, &[]));
        assert!(!is_read_only_audit_task(&build, &artifacts[..1]));
        assert_eq!(pick_primary_plan_artifact(&artifacts).unwrap().id, "a2");
        assert_eq!(
            pick_primary_plan_artifact(&artifacts[..1]).unwrap().id,
            "a1"
        );
    }

    fn step_labels(steps: &[PlanStep<'_>]) -> Vec<String> {
        steps.iter().map(|step| step.label.to_string()).collect()
    }

    #[test]
    fn builds_steps_with_and_without_a_document() {
        let questions = sample_questions();
        let steps = build_plan_steps(true, &refs(&questions));
        assert_eq!(
            step_labels(&steps),
            ["Plan", "Decision 1", "Decision 2", "Approve"]
        );
        assert_eq!(
            steps[1].kind,
            PlanStepKind::Decision {
                question_index: 0,
                question: &questions[0]
            }
        );
        assert_eq!(
            step_labels(&build_plan_steps(false, &refs(&questions))),
            ["Decision 1", "Decision 2", "Approve"]
        );
        assert!(build_plan_steps(true, &[]).is_empty());
        assert!(build_plan_steps(false, &[]).is_empty());
    }

    #[test]
    fn a_plan_file_counts_as_a_document_until_it_is_read_as_empty() {
        let plan = decision("plan", sample_questions());
        let mut spec = artifact("spec", "spec", "");
        spec.decision_id = Some("dec".to_string());
        spec.path = Some("/tmp/plan.md".to_string());
        let artifacts = [spec];
        let first_step = |loaded: &HashMap<String, String>| {
            step_labels(&build_plan_card_steps(&plan, &artifacts, &[], loaded)).remove(0)
        };
        let loaded = |text: &str| HashMap::from([("spec".to_string(), text.to_string())]);
        assert_eq!(first_step(&HashMap::new()), "Plan");
        assert_eq!(first_step(&loaded("# Plan")), "Plan");
        assert_eq!(first_step(&loaded(" ")), "Decision 1");
        assert_eq!(
            plan_document_text(artifacts.first(), &loaded("# Plan")),
            "# Plan"
        );
        assert_eq!(plan_document_text(None, &loaded("# Plan")), "");
    }

    #[test]
    fn section_previews_are_plain_text_without_code() {
        let body = "Replace **nested bordered boxes** with `1px` horizontal hairlines.\n\n- Flat hover-tinted rows for [radio choices](https://example.com)\n- Generous breathing room\n\n```css\n.deck-card { border: 1px solid var(--border-subtle); }\n```";
        assert_eq!(
            extract_section_preview(body, SECTION_PREVIEW_MAX),
            "Replace nested bordered boxes with 1px horizontal hairlines. · Flat hover-tinted rows for radio choices · Generous breathing room"
        );
        let clipped = extract_section_preview(body, 65);
        assert!(clipped.ends_with('…'));
        assert!(utf16_len(&clipped) <= 66);
        assert_eq!(extract_section_preview(" \n", 65), "");
    }

    #[test]
    fn labels_the_revise_button_with_its_note_count() {
        assert_eq!(format_revise_plan_label(0), "Revise Plan");
        assert_eq!(format_revise_plan_label(1), "Revise Plan (1 note)");
        assert_eq!(format_revise_plan_label(3), "Revise Plan (3 notes)");
    }

    #[test]
    fn asks_for_a_note_when_a_revision_says_nothing() {
        let empty = RevisionDraft {
            has_stepper: true,
            ..RevisionDraft::default()
        };
        let with_note = |note| RevisionDraft { note, ..empty };
        assert!(needs_revision_comment(empty));
        assert!(needs_revision_comment(with_note("“Harness constraint…” ")));
        assert!(needs_revision_comment(with_note("“First” “Second” ")));

        for ready in [
            with_note("Split phase 2"),
            with_note("“Harness constraint…” Remove this"),
            RevisionDraft {
                queued_section_notes: 2,
                ..empty
            },
            RevisionDraft {
                ready_attachments: 1,
                ..empty
            },
            RevisionDraft {
                is_approve_step: true,
                ..empty
            },
            RevisionDraft {
                is_approve_step: true,
                ..with_note("“Harness constraint…” ")
            },
        ] {
            assert!(!needs_revision_comment(ready));
        }
    }
}
