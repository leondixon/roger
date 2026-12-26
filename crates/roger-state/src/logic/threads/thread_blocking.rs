use super::text::{contains_word_ci, is_word_char, locale_cmp, strip_prefix_ci};
use super::time::parse_ms;
use roger_protocol::{OrchTask, OrchTaskBlocker, OrchTaskStatus};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Failed threads stay pickable for a while because they are often resumed.
const FAILED_CANDIDATE_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The backend adds how each blocker ended to the thread's next turn, so this only asks for the update.
pub const UPDATE_PLAN_REQUEST: &str =
    "Update this plan with the results of the threads it waited for.";

pub fn waiting_blockers(task: &OrchTask) -> impl Iterator<Item = &OrchTaskBlocker> {
    task.blocked_by
        .iter()
        .filter(|blocker| blocker.outcome.is_none())
}

pub fn is_thread_blocked(task: &OrchTask) -> bool {
    waiting_blockers(task).next().is_some()
}

/// Every blocker has ended, and the thread has not started a turn since.
pub fn is_thread_unblocked(task: &OrchTask) -> bool {
    !task.blocked_by.is_empty() && !is_thread_blocked(task)
}

pub fn is_linear_blocker(blocker: &OrchTaskBlocker) -> bool {
    blocker.kind == "linear" || !blocker.task_id.starts_with("otask_")
}

fn blockers_noun(blockers: &[&OrchTaskBlocker]) -> &'static str {
    let linear = blockers
        .iter()
        .filter(|blocker| is_linear_blocker(blocker))
        .count();
    match linear {
        0 => "threads",
        n if n == blockers.len() => "tickets",
        _ => "blockers",
    }
}

pub fn format_waiting_label(task: &OrchTask) -> String {
    let waiting: Vec<_> = waiting_blockers(task).collect();
    let total = task
        .blocked_by
        .iter()
        .filter(|blocker| blocker.outcome.as_deref() != Some("removed"))
        .count();
    if let ([only], 1) = (waiting.as_slice(), total) {
        return format!("Waiting for {}", only.title);
    }
    let noun = blockers_noun(&waiting);
    if waiting.len() == total {
        format!("Waiting for {total} {noun}")
    } else {
        format!("Waiting for {} of {total} {noun}", waiting.len())
    }
}

pub fn outcome_label(outcome: &str) -> Option<&'static str> {
    Some(match outcome {
        "merged" => "Merged",
        "closed" => "Closed",
        "cancelled" => "Cancelled",
        "discarded" => "Deleted",
        "removed" => "Removed",
        "completed" => "Completed",
        "canceled" => "Canceled",
        _ => return None,
    })
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Say how the blockers ended, e.g. "Orbit mock A was merged. 5 threads were deleted."
pub fn format_blocker_outcomes(blockers: &[OrchTaskBlocker]) -> String {
    let mut sentences = Vec::new();
    for (outcome, ending) in [
        ("merged", "merged"),
        ("closed", "closed"),
        ("cancelled", "cancelled"),
        ("discarded", "deleted"),
        ("completed", "completed"),
        ("canceled", "canceled"),
        ("removed", "taken off the list"),
    ] {
        let matched: Vec<_> = blockers
            .iter()
            .filter(|blocker| blocker.outcome.as_deref() == Some(outcome))
            .collect();
        if matched.is_empty() {
            continue;
        }
        let subject = if matched.len() > 2 {
            format!("{} {}", matched.len(), blockers_noun(&matched))
        } else {
            let titles: Vec<_> = matched
                .iter()
                .map(|blocker| format!("“{}”", blocker.title))
                .collect();
            join_names(&titles)
        };
        let verb = if matched.len() == 1 { "was" } else { "were" };
        sentences.push(format!("{subject} {verb} {ending}."));
    }
    sentences.join(" ")
}

/// Follow open waits from `task_id`; true when they lead to `target_id`.
fn waits_for<'a>(
    task_id: &'a str,
    target_id: &str,
    by_id: &HashMap<&str, &'a OrchTask>,
    seen: &mut HashSet<&'a str>,
) -> bool {
    if !seen.insert(task_id) {
        return false;
    }
    let Some(task) = by_id.get(task_id) else {
        return false;
    };
    waiting_blockers(task).any(|blocker| {
        blocker.task_id == target_id || waits_for(&blocker.task_id, target_id, by_id, seen)
    })
}

fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| !text.is_empty())
}

/// Threads that `self_id` could wait for, newest first.
pub fn block_candidates<'a>(
    tasks: impl IntoIterator<Item = &'a OrchTask>,
    self_id: &str,
    acknowledged_ids: &[&str],
    now_ms: i64,
) -> Vec<&'a OrchTask> {
    let tasks: Vec<&OrchTask> = tasks.into_iter().collect();
    let by_id: HashMap<&str, &OrchTask> =
        tasks.iter().map(|task| (task.id.as_str(), *task)).collect();
    let own = by_id.get(self_id).copied();
    if own.is_some_and(|task| is_set(&task.parent_task_id)) {
        return Vec::new();
    }
    let already_waiting: HashSet<&str> = own
        .into_iter()
        .flat_map(waiting_blockers)
        .map(|blocker| blocker.task_id.as_str())
        .collect();
    let can_wait_for = |task: &OrchTask| {
        if is_set(&task.parent_task_id)
            || task.id == self_id
            || already_waiting.contains(task.id.as_str())
            || task.merge_in_progress
        {
            return false;
        }
        match task.status {
            OrchTaskStatus::Cancelled | OrchTaskStatus::Shipping => false,
            OrchTaskStatus::Completed => {
                !is_set(&task.merged_at)
                    && !is_set(&task.acknowledged_at)
                    && !acknowledged_ids.contains(&task.id.as_str())
            }
            OrchTaskStatus::Failed => parse_ms(&task.updated_at)
                .is_none_or(|updated| now_ms - updated <= FAILED_CANDIDATE_WINDOW_MS),
            _ => true,
        }
    };
    let mut candidates: Vec<_> = tasks
        .into_iter()
        .filter(|task| {
            can_wait_for(task) && !waits_for(&task.id, self_id, &by_id, &mut HashSet::new())
        })
        .collect();
    candidates.sort_by(|a, b| locale_cmp(&b.created_at, &a.created_at));
    candidates
}

const SELF_WORDS: &[&str] = &[
    "this", "it", "that", "we", "i", "you", "plan", "card", "thread", "task", "work",
];
const NEGATIONS: &[&str] = &[
    "not",
    "never",
    "no longer",
    "no need to",
    "no need",
    "without",
    "cannot",
    "stop",
    "stopped",
    "instead of",
    "rather than",
    "dont",
    "doesnt",
    "didnt",
    "isnt",
    "wont",
    "cant",
    "shouldnt",
];
const MAX_CHARS_AFTER_NEGATION: usize = 24;
/// "add a wait for" is about something in the work, not about this card.
const NOUN_USES: &[&str] = &["a", "an", "the", "add", "adds", "adding", "no"];
const ENDED_WORDS: &[&str] = &[
    "done",
    "merge",
    "merged",
    "merges",
    "finish",
    "finishes",
    "finished",
    "complete",
    "completes",
    "completed",
    "land",
    "lands",
    "landed",
    "settled",
    "close",
    "closed",
    "ready",
    "through",
    "over",
];
const DEPEND_WORDS: &[&str] = &[
    "depends",
    "depend",
    "depending",
    "dependent",
    "dependant",
    "relies",
    "rely",
];
const OBJECT_END_WORDS: &[&str] = &[
    "before", "then", "because", "so that", "so", "since", "and then", "and i", "and we", "which",
    "while", "but", "if",
];
const COMMAND_WORDS: &[&str] = &[
    "please", "i", "we", "do", "write", "start", "update", "run", "make",
];
const PRONOUNS: &[&str] = &[
    "them",
    "those",
    "these",
    "they",
    "it",
    "that",
    "both",
    "all",
    "everything",
];
const PRONOUN_TAILS: &[&str] = &[
    "all",
    "both",
    "to",
    "are",
    "is",
    "have",
    "of",
    "be",
    "been",
    "get",
    "finish",
    "finished",
    "finishes",
    "done",
    "first",
    "merge",
    "merged",
    "complete",
    "completed",
    "land",
    "landed",
    "thread",
    "threads",
    "card",
    "cards",
    "task",
    "tasks",
    "one",
    "ones",
];
const THREAD_WORDS: &[&str] = &["thread", "threads", "card", "cards", "task", "tasks"];

/// Text as characters, so that offsets stay valid whatever the user typed.
struct Scan<'a>(&'a [char]);

impl Scan<'_> {
    fn is_word_at(&self, index: usize) -> bool {
        self.0.get(index).copied().is_some_and(is_word_char)
    }

    fn is_boundary(&self, index: usize) -> bool {
        (index > 0 && self.is_word_at(index - 1)) != self.is_word_at(index)
    }

    fn literal(&self, at: usize, text: &str) -> Option<usize> {
        let mut index = at;
        for expected in text.chars() {
            if !self.0.get(index)?.eq_ignore_ascii_case(&expected) {
                return None;
            }
            index += 1;
        }
        Some(index)
    }

    fn any_literal(&self, at: usize, options: &[&str]) -> Option<usize> {
        options.iter().find_map(|option| self.literal(at, option))
    }

    fn any_word(&self, at: usize, options: &[&str]) -> Option<usize> {
        if !self.is_boundary(at) {
            return None;
        }
        options
            .iter()
            .filter_map(|option| self.literal(at, option))
            .find(|end| self.is_boundary(*end))
    }

    fn skip_spaces(&self, at: usize) -> usize {
        self.0[at..]
            .iter()
            .position(|c| !c.is_whitespace())
            .map_or(self.0.len(), |skipped| at + skipped)
    }

    fn spaces(&self, at: usize) -> Option<usize> {
        let end = self.skip_spaces(at);
        (end > at).then_some(end)
    }

    fn trimmed_len(&self) -> usize {
        self.0
            .iter()
            .rposition(|c| !c.is_whitespace())
            .map_or(0, |last| last + 1)
    }

    fn ends_with_word(&self, end: usize, options: &[&str]) -> bool {
        options.iter().any(|option| {
            let len = option.chars().count();
            end >= len && self.any_word(end - len, &[option]) == Some(end)
        })
    }
}

fn is_negated(sentence: &Scan) -> bool {
    let len = sentence.0.len();
    let near_end = |end: usize| {
        let tail = &sentence.0[end..];
        tail.len() <= MAX_CHARS_AFTER_NEGATION && !tail.iter().any(|c| ",;:".contains(*c))
    };
    (0..len)
        .filter(|start| sentence.is_boundary(*start))
        .any(|start| {
            if sentence.any_word(start, NEGATIONS).is_some_and(near_end) {
                return true;
            }
            let mut end = start;
            while sentence.is_word_at(end) {
                end += 1;
            }
            let is_contraction = end >= start + 2
                && sentence.0[end - 1].eq_ignore_ascii_case(&'n')
                && matches!(sentence.0.get(end), Some('\'' | '’'));
            is_contraction
                && sentence
                    .literal(end + 1, "t")
                    .is_some_and(|end| sentence.is_boundary(end) && near_end(end))
        })
}

fn is_noun_use(sentence: &Scan) -> bool {
    let end = sentence.trimmed_len();
    end < sentence.0.len() && sentence.ends_with_word(end, NOUN_USES)
}

/// True when the words before a phrase make it about this card.
fn is_about_this_card(sentence: &Scan, joining_words: &[&str]) -> bool {
    let end = sentence.trimmed_len();
    if end == 0 || ",;:".contains(sentence.0[end - 1]) {
        return true;
    }
    if sentence.0.get(end) == Some(&' ') && sentence.ends_with_word(end, joining_words) {
        return true;
    }
    if sentence.ends_with_word(end, SELF_WORDS) {
        return true;
    }
    let mut word_start = end;
    while word_start > 0 && sentence.is_word_at(word_start - 1) {
        word_start -= 1;
    }
    word_start < end
        && word_start > 0
        && sentence.0[word_start - 1] == ' '
        && sentence.ends_with_word(word_start - 1, SELF_WORDS)
}

#[derive(Clone, Copy)]
enum BlockPhrase {
    DependsOn,
    BlockedBy,
    WaitFor,
    HoldUntil,
    OnHoldFor,
    AfterEnded,
}

impl BlockPhrase {
    const ALL: [Self; 6] = [
        Self::DependsOn,
        Self::BlockedBy,
        Self::WaitFor,
        Self::HoldUntil,
        Self::OnHoldFor,
        Self::AfterEnded,
    ];

    fn match_at(self, text: &Scan, at: usize) -> Option<usize> {
        if !text.is_boundary(at) {
            return None;
        }
        match self {
            Self::DependsOn => {
                let end = text.any_literal(at, DEPEND_WORDS)?;
                text.spaces(text.any_literal(end, &[" upon", " on"])?)
            }
            Self::BlockedBy => {
                let end = text.literal(at, "blocked ")?;
                text.spaces(text.any_literal(end, &["by", "on", "until", "behind"])?)
            }
            Self::WaitFor => {
                let end = text.any_literal(at, &["waiting ", "waits ", "wait "])?;
                text.spaces(text.any_literal(end, &["for", "on", "until", "till"])?)
            }
            Self::HoldUntil => {
                let until = |at| text.spaces(text.any_literal(at, &[" until", " till"])?);
                if let Some(end) = text.literal(at, "on hold").and_then(until) {
                    return Some(end);
                }
                let verb_end = text.any_word(at, &["hold", "holding", "park", "pause"])?;
                for end in verb_end..=(verb_end + 40).min(text.0.len()) {
                    if let Some(end) = until(end) {
                        return Some(end);
                    }
                    if text.0.get(end).is_some_and(|c| ".!?\n".contains(*c)) {
                        return None;
                    }
                }
                None
            }
            Self::OnHoldFor => text.spaces(text.literal(at, "on hold for")?),
            Self::AfterEnded => {
                let word_end = text.any_literal(at, &["after", "once"])?;
                let spaces_end = text.spaces(word_end)?;
                (word_end + 1..=spaces_end)
                    .rev()
                    .find(|start| Self::ends_within_sentence(text, *start))
            }
        }
    }

    fn ends_within_sentence(text: &Scan, start: usize) -> bool {
        let limit = text.0[start..]
            .iter()
            .take(120)
            .take_while(|c| !".!?\n".contains(**c))
            .count();
        (1..=limit).any(|skipped| text.any_word(start + skipped, ENDED_WORDS).is_some())
    }

    fn accepts(self, sentence: &Scan) -> bool {
        match self {
            Self::DependsOn => {
                is_about_this_card(sentence, &["and", "but", "so", "because", "since", "as"])
            }
            Self::BlockedBy => is_about_this_card(
                sentence,
                &[
                    "and", "but", "so", "because", "since", "as", "mark", "keep", "is", "be",
                    "are", "get",
                ],
            ),
            _ => true,
        }
    }
}

fn object_end(text: &Scan, start: usize) -> usize {
    (start..text.0.len())
        .find(|&at| {
            if ".!?;\n".contains(text.0[at]) {
                return true;
            }
            let after_comma = if text.0[at] == ',' { at + 1 } else { at };
            let word = text.skip_spaces(after_comma);
            (word > after_comma && text.any_word(word, OBJECT_END_WORDS).is_some())
                || (after_comma > at && text.any_word(word, COMMAND_WORDS).is_some())
        })
        .unwrap_or(text.0.len())
}

fn is_pronoun_object(subject: &str) -> bool {
    let is_one_of = |word: &str, options: &[&str]| {
        options
            .iter()
            .any(|option| option.eq_ignore_ascii_case(word))
    };
    let mut words = subject.split(' ');
    words.next().is_some_and(|word| is_one_of(word, PRONOUNS))
        && words.all(|word| is_one_of(word, PRONOUN_TAILS))
}

/// Quoted plan text can hold these phrases too, but only the user's own words are a request.
fn hide_quotes(text: &[char]) -> Vec<char> {
    let mut own = text.to_vec();
    let mut index = 0;
    while index < own.len() {
        let quote_len = (own[index] == '“')
            .then(|| own[index..].iter().position(|c| matches!(c, '”' | '\n')))
            .flatten()
            .filter(|end| own[index + end] == '”');
        match quote_len {
            Some(end) => {
                own[index..=index + end].fill('\u{1}');
                index += end + 1;
            }
            None => index += 1,
        }
    }
    own
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRequest {
    /// The words that name what to wait for.
    pub subject: String,
    /// The subject came from earlier words because the phrase only said "them".
    pub from_context: bool,
}

/// Find a request to hold this card for other threads, such as "wait for the orbit mocks".
pub fn find_block_request(text: &str) -> Option<BlockRequest> {
    let chars: Vec<char> = text.chars().collect();
    let hidden = hide_quotes(&chars);
    let own = Scan(&hidden);
    for phrase in BlockPhrase::ALL {
        let mut at = 0;
        while at < hidden.len() {
            let Some(start) = phrase.match_at(&own, at) else {
                at += 1;
                continue;
            };
            let sentence_start = hidden[..at]
                .iter()
                .rposition(|c| ".!?\n".contains(*c))
                .map_or(0, |end| end + 1);
            let sentence = Scan(&hidden[sentence_start..at]);
            let phrase_at = at;
            at = start;
            if is_negated(&sentence) || is_noun_use(&sentence) || !phrase.accepts(&sentence) {
                continue;
            }
            let subject: String = chars[start..object_end(&own, start)].iter().collect();
            let subject = subject.trim_end_matches(|c: char| c.is_whitespace() || c == ',');
            if subject.is_empty() {
                continue;
            }
            let from_context = is_pronoun_object(subject);
            return Some(BlockRequest {
                subject: if from_context {
                    chars[..phrase_at].iter().collect()
                } else {
                    subject.to_owned()
                },
                from_context,
            });
        }
    }
    None
}

static STOP_WORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "a an the this that these those them they it its i ive im id we weve you your my our me us of to for on in at by
  with from into be been being is are was were am do does did done has have had having get gets getting got go goes
  going will would can could should may might must want wants need needs like let lets just now then so also too still
  currently already first please all any both each every other others some more one ones few couple of and or but plus
  as if when once after before until till while because since about up out over off there here what which who how
  thread threads card cards task tasks plan plans agent agents work working running run runs open finish finished
  finishes complete completed completes merged merges landed lands settled closed closes ready through wait waiting
  hold holding new two three four five six seven eight nine ten"
        .split_whitespace()
        .collect()
});

fn tokenize(text: &str) -> Vec<String> {
    let text: String = text.chars().filter(|c| !matches!(c, '\'' | '’')).collect();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .enumerate()
        .filter_map(|(index, word)| {
            // why: "mock A" names a letter, while "a mock" is only an article.
            if word == "A" {
                return (index > 0).then(|| "a".to_owned());
            }
            let mut word = word.to_lowercase();
            if STOP_WORDS.contains(word.as_str()) {
                return None;
            }
            if word.chars().count() > 3 && word.ends_with('s') && !word.ends_with("ss") {
                word.pop();
            }
            Some(word)
        })
        .collect()
}

fn title_tokens(title: &str) -> HashSet<String> {
    let start = title.trim_start();
    let name = ["plan", "fix", "build", "research", "audit"]
        .iter()
        .find_map(|kind| strip_prefix_ci(start, kind)?.trim_start().strip_prefix(':'))
        .unwrap_or(title);
    tokenize(name).into_iter().collect()
}

struct TitledThread<'a> {
    task: &'a OrchTask,
    words: HashSet<String>,
}

fn best_matches<'a>(
    tokens: &[String],
    titles: &[TitledThread<'a>],
    from_context: bool,
) -> Vec<&'a OrchTask> {
    let score = |title: &TitledThread| {
        tokens
            .iter()
            .filter(|token| title.words.contains(*token))
            .count()
    };
    let best = titles.iter().map(score).max().unwrap_or(0);
    let enough = best > 0 && (best * 2 >= tokens.len() || (from_context && best >= 2));
    if !enough {
        return Vec::new();
    }
    titles
        .iter()
        .filter(|title| score(title) == best)
        .map(|title| title.task)
        .collect()
}

fn task_ids_in(text: &str) -> HashSet<&str> {
    let mut ids = HashSet::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("otask_") {
        let start = from + found;
        let name = start + "otask_".len();
        let len = text[name..]
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .unwrap_or(text.len() - name);
        if len > 0 && !text[..start].ends_with(is_word_char) {
            ids.insert(&text[start..name + len]);
        }
        from = name + len;
    }
    ids
}

fn split_names(subject: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut from = 0;
    let mut index = 0;
    while let Some(c) = subject[index..].chars().next() {
        let rest = &subject[index..];
        let separator = if matches!(c, ',' | '&' | '+') {
            Some(1)
        } else if subject[..index].ends_with(is_word_char) {
            None
        } else {
            ["and", "plus"].into_iter().find_map(|word| {
                let after = strip_prefix_ci(rest, word)?;
                (!after.starts_with(is_word_char)).then_some(word.len())
            })
        };
        match separator {
            Some(len) => {
                names.push(&subject[from..index]);
                index += len;
                from = index;
            }
            None => index += c.len_utf8(),
        }
    }
    names.push(&subject[from..]);
    names
}

fn is_number(token: &str) -> bool {
    token.bytes().all(|b| b.is_ascii_digit())
}

/// A lone letter or a number, such as the "B" in "mocks A and B".
fn is_label(token: &str) -> bool {
    let mut chars = token.chars();
    let is_letter = chars.next().is_some_and(char::is_alphabetic) && chars.next().is_none();
    is_letter || is_number(token)
}

/// Threads whose titles the request names, in candidate order.
pub fn match_threads<'a>(request: &BlockRequest, candidates: &[&'a OrchTask]) -> Vec<&'a OrchTask> {
    let ids = task_ids_in(&request.subject);
    if !ids.is_empty() {
        return candidates
            .iter()
            .copied()
            .filter(|task| ids.contains(task.id.as_str()))
            .collect();
    }

    let titles: Vec<_> = candidates
        .iter()
        .map(|task| TitledThread {
            task,
            words: title_tokens(&task.title),
        })
        .collect();
    let words_of = |text: &str| {
        let mut words: Vec<String> = Vec::new();
        for token in tokenize(text) {
            let known = !is_number(&token) || titles.iter().any(|t| t.words.contains(&token));
            if known && !words.contains(&token) {
                words.push(token);
            }
        }
        words
    };

    let whole = words_of(&request.subject);
    let names: Vec<_> = split_names(&request.subject)
        .into_iter()
        .map(words_of)
        .collect();
    if request.from_context || names.len() == 1 {
        return best_matches(&whole, &titles, request.from_context);
    }
    let full: Vec<_> = titles
        .iter()
        .filter(|title| !whole.is_empty() && whole.iter().all(|word| title.words.contains(word)))
        .map(|title| title.task)
        .collect();
    if !full.is_empty() {
        return full;
    }

    // why: in "orbit mocks A and B", a lone letter or number belongs to the name before it.
    let mut lead: Vec<String> = Vec::new();
    let mut found: HashSet<&str> = HashSet::new();
    for name in names {
        if name.is_empty() {
            continue;
        }
        let tokens = if name.iter().all(|token| is_label(token)) {
            [lead, name].concat()
        } else {
            name
        };
        found.extend(
            best_matches(&tokens, &titles, false)
                .iter()
                .map(|task| task.id.as_str()),
        );
        lead = tokens
            .into_iter()
            .filter(|token| !is_label(token))
            .collect();
    }
    candidates
        .iter()
        .copied()
        .filter(|task| found.contains(task.id.as_str()))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockSuggestion<'a> {
    pub subject: String,
    pub matches: Vec<&'a OrchTask>,
}

/// Threads to offer when a card note asks to wait. None when the note asks for nothing, or names
/// something that is neither an open thread nor called one, like "depends on the theme".
pub fn suggest_block<'a>(text: &str, candidates: &[&'a OrchTask]) -> Option<BlockSuggestion<'a>> {
    let request = find_block_request(text)?;
    let matches = match_threads(&request, candidates);
    let names_a_thread = || {
        THREAD_WORDS
            .iter()
            .any(|word| contains_word_ci(&request.subject, word))
    };
    if matches.is_empty() && !names_a_thread() {
        return None;
    }
    Some(BlockSuggestion {
        subject: request.subject,
        matches,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testing::{ids, merge, task};
    use super::*;
    use serde_json::{json, Value};

    fn thread(id: &str, title: &str, patch: Value) -> OrchTask {
        let mut value = json!({
            "title": title,
            "created_at": "2026-12-23T10:00:00Z",
            "updated_at": "2026-12-23T11:00:00Z"
        });
        merge(&mut value, patch);
        task(id, "running", value)
    }

    fn blocker(id: &str, outcome: Option<&str>) -> OrchTaskBlocker {
        OrchTaskBlocker {
            task_id: id.into(),
            title: id.into(),
            outcome: outcome.map(str::to_owned),
            created_at: "2026-12-23T10:00:00Z".into(),
            ..Default::default()
        }
    }

    fn thread_blocker(id: &str, outcome: Option<&str>) -> OrchTaskBlocker {
        OrchTaskBlocker {
            title: id.into(),
            kind: "thread".into(),
            ..blocker(&format!("otask_{id}"), outcome)
        }
    }

    fn linear_blocker(id: &str, outcome: Option<&str>) -> OrchTaskBlocker {
        OrchTaskBlocker {
            kind: "linear".into(),
            ..blocker(id, outcome)
        }
    }

    fn blocked(blocked_by: Vec<OrchTaskBlocker>) -> OrchTask {
        OrchTask {
            blocked_by,
            ..Default::default()
        }
    }

    fn threads() -> Vec<OrchTask> {
        [
            ("A", "Orbit mock A (Opus): 3D solar system"),
            ("B", "Orbit mock B (Opus): space station"),
            ("C", "Orbit mock C (Opus): holographic command table"),
            ("D", "Orbit mock D (Neon): galaxy map"),
            ("E", "Orbit mock E (Neon): floating islands"),
            ("F", "Orbit mock F (Neon): neon reactor core"),
            (
                "readme",
                "Plan: README refresh + Orchestrator demo video (orbit view)",
            ),
            ("chat", "Plan: Remove the chat area, Orchestrator only"),
            ("mcp", "Plan: Dedicated card for adding MCP integrations"),
        ]
        .map(|(id, title)| thread(id, title, json!({})))
        .into()
    }

    fn suggested(text: &str) -> Option<Vec<String>> {
        let threads = threads();
        let candidates: Vec<_> = threads.iter().collect();
        suggest_block(text, &candidates)
            .map(|suggestion| suggestion.matches.iter().map(|t| t.id.clone()).collect())
    }

    fn now() -> i64 {
        parse_ms("2026-12-23T12:00:00Z").unwrap()
    }

    #[test]
    fn spots_a_request_to_wait() {
        let mocks: &[&str] = &["A", "B", "C", "D", "E", "F"];
        let cases: &[(&str, &[&str])] = &[
            (
                "I've got orbit mock threads going now, so I want to wait for them",
                mocks,
            ),
            ("this depends on the orbit mocks", mocks),
            ("Depends on the orbit mocks", mocks),
            ("Hold this until the orbit mocks are done", mocks),
            (
                "Looks good, but it is blocked by the six orbit mocks.",
                mocks,
            ),
            ("once the orbit mocks are merged, update the plan", mocks),
            ("put this on hold until the orbit mocks finish", mocks),
            ("wait for the galaxy map mock", &["D"]),
            (
                "wait for the galaxy map mock before you change anything",
                &["D"],
            ),
            ("blocked by the MCP integrations card", &["mcp"]),
            ("wait for orbit mocks A and D", &["A", "D"]),
            ("wait for the galaxy map and the space station", &["B", "D"]),
            ("I'm waiting on the README refresh", &["readme"]),
        ];
        for (text, expected) in cases {
            assert_eq!(
                suggested(text).as_deref(),
                Some(&expected.iter().map(|id| id.to_string()).collect::<Vec<_>>()[..]),
                "{text}"
            );
        }
    }

    #[test]
    fn matches_an_exact_thread_id() {
        let mut threads = threads();
        threads.push(thread("otask_12-ab", "Something", json!({})));
        let candidates: Vec<_> = threads.iter().collect();
        let suggestion = suggest_block("wait for otask_12-ab", &candidates).unwrap();
        assert_eq!(ids(&suggestion.matches), ["otask_12-ab"]);
    }

    #[test]
    fn offers_an_empty_pick_when_it_names_a_thread_that_is_not_open() {
        assert_eq!(suggested("wait for the billing thread"), Some(vec![]));
    }

    #[test]
    fn ignores_text_that_is_not_a_request() {
        for text in [
            "the button depends on the theme",
            "the toggle depends on the orbit view",
            "add a wait for the spinner",
            "add a wait for the orbit view",
            "don't wait for the orbit mocks",
            "don’t wait for the orbit mocks",
            "this no longer depends on the orbit mocks",
            "This is not blocked by the MCP integrations card",
            "Use a bigger font",
            "Why does it say “this depends on the orbit mocks” here?",
            "",
        ] {
            assert_eq!(suggested(text), None, "{text}");
        }
    }

    #[test]
    fn keeps_offsets_right_after_multibyte_text() {
        let request =
            find_block_request("Très bien 😀, wait for the café thread, please go").unwrap();
        assert_eq!(request.subject, "the café thread");
    }

    #[test]
    fn candidates_leave_out_this_thread_ended_threads_and_anything_that_would_loop() {
        let waits = |id: &str, outcome: Option<&str>| json!({ "blocked_by": [serde_json::to_value(blocker(id, outcome)).unwrap()] });
        let at = "2026-12-23T11:00:00Z";
        let tasks = [
            thread("self", "Self", json!({})),
            thread("open", "Open", json!({})),
            thread("review", "Review", json!({ "status": "completed" })),
            thread(
                "merged",
                "Merged",
                json!({ "status": "completed", "merged_at": at }),
            ),
            thread(
                "closed",
                "Closed",
                json!({ "status": "completed", "acknowledged_at": at }),
            ),
            thread("hidden", "Hidden", json!({ "status": "completed" })),
            thread("cancelled", "Cancelled", json!({ "status": "cancelled" })),
            thread("failed", "Failed", json!({ "status": "failed" })),
            thread(
                "old",
                "Old",
                json!({ "status": "failed", "updated_at": "2026-12-01T00:00:00Z" }),
            ),
            thread("direct", "Direct", waits("self", None)),
            thread("indirect", "Indirect", waits("direct", None)),
            thread("was", "Was", waits("self", Some("removed"))),
        ];
        assert_eq!(
            ids(&block_candidates(&tasks, "self", &["hidden"], now())),
            ["open", "review", "failed", "was"]
        );
    }

    #[test]
    fn candidates_leave_out_threads_that_are_merging_right_now() {
        let tasks = [
            thread("self", "Self", json!({})),
            thread("shipping", "Shipping", json!({ "status": "shipping" })),
            thread(
                "merging",
                "Merging",
                json!({ "status": "ready_to_ship", "merge_in_progress": true }),
            ),
            thread("ready", "Ready", json!({ "status": "ready_to_ship" })),
        ];
        assert_eq!(
            ids(&block_candidates(&tasks, "self", &[], now())),
            ["ready"]
        );
    }

    #[test]
    fn candidates_leave_out_threads_it_already_waits_for() {
        let mut own = thread("self", "Self", json!({}));
        own.blocked_by = vec![blocker("open", None), blocker("done", Some("removed"))];
        let tasks = [
            own,
            thread("open", "Open", json!({})),
            thread("done", "Done", json!({})),
        ];
        assert_eq!(ids(&block_candidates(&tasks, "self", &[], now())), ["done"]);
    }

    #[test]
    fn candidates_are_newest_first() {
        let tasks = [
            thread(
                "old",
                "Old",
                json!({ "created_at": "2026-12-22T10:00:00Z" }),
            ),
            thread("new", "New", json!({})),
        ];
        assert_eq!(
            ids(&block_candidates(&tasks, "self", &[], now())),
            ["new", "old"]
        );
    }

    #[test]
    fn is_blocked_until_every_blocker_has_ended() {
        let part = blocked(vec![blocker("a", Some("merged")), blocker("b", None)]);
        let all = blocked(vec![
            blocker("a", Some("merged")),
            blocker("b", Some("discarded")),
        ]);
        let none = blocked(vec![]);
        assert_eq!(
            (is_thread_blocked(&part), is_thread_unblocked(&part)),
            (true, false)
        );
        assert_eq!(
            (is_thread_blocked(&all), is_thread_unblocked(&all)),
            (false, true)
        );
        assert_eq!(
            (is_thread_blocked(&none), is_thread_unblocked(&none)),
            (false, false)
        );
    }

    #[test]
    fn counts_what_is_left() {
        let label = |blockers: Vec<OrchTaskBlocker>| format_waiting_label(&blocked(blockers));
        let (t, l) = (thread_blocker, linear_blocker);
        assert_eq!(label(vec![t("Mock A", None)]), "Waiting for Mock A");
        assert_eq!(
            label(vec![t("a", None), t("b", None)]),
            "Waiting for 2 threads"
        );
        assert_eq!(
            label(vec![t("a", None), t("b", Some("merged")), t("c", None)]),
            "Waiting for 2 of 3 threads"
        );
        assert_eq!(
            label(vec![t("Mock A", None), t("b", Some("removed"))]),
            "Waiting for Mock A"
        );
        assert_eq!(label(vec![l("ENG-1", None)]), "Waiting for ENG-1");
        assert_eq!(
            label(vec![l("ENG-1", None), l("ENG-2", None)]),
            "Waiting for 2 tickets"
        );
        assert_eq!(
            label(vec![
                l("ENG-1", None),
                l("ENG-2", Some("completed")),
                l("ENG-3", None)
            ]),
            "Waiting for 2 of 3 tickets"
        );
        assert_eq!(
            label(vec![l("ENG-1", None), t("a", None)]),
            "Waiting for 2 blockers"
        );
    }

    #[test]
    fn identifies_linear_blockers_by_kind_or_non_otask_id() {
        let of = |kind: &str, id: &str| {
            is_linear_blocker(&OrchTaskBlocker {
                kind: kind.into(),
                ..blocker(id, None)
            })
        };
        assert!(of("linear", "otask_weird"));
        assert!(of("", "ENG-42"));
        assert!(!of("thread", "otask_123"));
        assert!(!of("", "otask_123"));
    }

    #[test]
    fn says_how_each_blocker_ended() {
        assert_eq!(outcome_label("completed"), Some("Completed"));
        assert_eq!(outcome_label("canceled"), Some("Canceled"));
        assert_eq!(
            format_blocker_outcomes(&[
                thread_blocker("A", Some("merged")),
                thread_blocker("B", Some("discarded")),
                thread_blocker("C", Some("discarded")),
                thread_blocker("D", Some("discarded")),
                thread_blocker("E", Some("closed")),
                thread_blocker("F", Some("closed")),
            ]),
            "“A” was merged. “E” and “F” were closed. 3 threads were deleted."
        );
        assert_eq!(
            format_blocker_outcomes(&[
                linear_blocker("ENG-1", Some("completed")),
                linear_blocker("ENG-2", Some("completed")),
                linear_blocker("ENG-3", Some("completed")),
                linear_blocker("ENG-4", Some("canceled")),
            ]),
            "3 tickets were completed. “ENG-4” was canceled."
        );
        assert_eq!(
            format_blocker_outcomes(&[
                linear_blocker("ENG-1", Some("removed")),
                thread_blocker("A", Some("removed")),
                linear_blocker("ENG-2", Some("removed")),
            ]),
            "3 blockers were taken off the list."
        );
    }
}
