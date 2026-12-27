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

pub fn is_read_only_audit_task(task: &OrchTask, artifacts: &[OrchArtifact]) -> bool {
    if task.changed_code || has_text(task.worktree_path.as_deref()) {
        return false;
    }
    !task.suggested_actions.is_empty()
        || artifacts
            .iter()
            .any(|a| matches!(a.kind.as_str(), "doc" | "spec" | "mermaid"))
}

fn strip_hashes(text: &str) -> &str {
    let rest = text.trim_start_matches('#');
    if rest.len() < text.len() {
        trim_start(rest)
    } else {
        text
    }
}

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

struct RawSection<'a> {
    level: usize,
    heading: &'a str,
    lines: Vec<&'a str>,
}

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

pub(super) fn significant_tokens(raw: &str) -> HashSet<String> {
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

pub fn needs_revision_comment(draft: RevisionDraft<'_>) -> bool {
    draft.has_stepper
        && !draft.is_approve_step
        && draft.ready_attachments == 0
        && draft.queued_section_notes == 0
        && !has_note_commentary(draft.note)
}

/// why: empty without questions, as such a card needs no stepper.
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

#[derive(Debug, Clone, Copy)]
pub struct BuildModelChoice<'a> {
    pub is_plan: bool,
    pub current_model: &'a str,
    pub current_agent_id: &'a str,
    pub target_model: Option<&'a str>,
    pub target_agent_id: Option<&'a str>,
}

impl<'a> BuildModelChoice<'a> {
    fn switch_target(&self) -> Option<&'a str> {
        let target = trim(self.target_model.unwrap_or(DEFAULT_STAGE2_BUILD_MODEL));
        let differs = trim(self.current_model).to_lowercase() != target.to_lowercase();
        (self.is_plan && !target.is_empty() && differs).then_some(target)
    }
}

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

pub fn resolve_approval_build_model<'a>(
    choice: BuildModelChoice<'a>,
    action: PlanAction,
    use_build_model: bool,
) -> Option<&'a str> {
    choice
        .switch_target()
        .filter(|_| action == PlanAction::Approve && use_build_model)
}
