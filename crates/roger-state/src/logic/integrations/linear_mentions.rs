use super::slash_skills::{match_trigger, replace_trigger, TokenEdit, TriggerMatch};
use super::text::{eq_ignore_case, non_empty, starts_with_ignore_case, utf16_len, utf16_prefix};
use roger_protocol::{AttachedContextItem, LinearIssue, SkillInfo};
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

pub const PREVIEW_TEXT_MAX: usize = 260;
pub const PREVIEW_MARKDOWN_MAX: usize = 2400;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinearIssuePreview {
    pub code: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub status_type: Option<String>,
    pub priority: String,
    pub assignee: String,
    pub labels: Vec<String>,
    pub url: Option<String>,
}

pub fn issue_code(issue: &LinearIssue) -> &str {
    non_empty(&issue.identifier).unwrap_or(&issue.id)
}

fn meaningful_priority(priority: &str) -> &str {
    let priority = priority.trim();
    if ["none", "no priority"]
        .iter()
        .any(|none| priority.eq_ignore_ascii_case(none))
    {
        ""
    } else {
        priority
    }
}

pub fn issue_preview(issue: &LinearIssue) -> LinearIssuePreview {
    let code = issue_code(issue);
    LinearIssuePreview {
        code: code.to_string(),
        title: non_empty(&issue.title).unwrap_or(code).to_string(),
        description: issue.description.trim().to_string(),
        status: issue.status.clone(),
        status_type: issue.status_type.clone(),
        priority: meaningful_priority(&issue.priority).to_string(),
        assignee: issue.assignee.clone(),
        labels: issue
            .labels
            .iter()
            .filter(|label| !label.trim().is_empty())
            .cloned()
            .collect(),
        url: non_empty(&issue.url).map(str::to_string),
    }
}

/// Carries what both the backend's prompt and the preview popup need.
pub fn linear_context_item(issue: &LinearIssue) -> AttachedContextItem {
    let preview = issue_preview(issue);
    let recent = &issue.comments[issue.comments.len().saturating_sub(3)..];
    let comments: Vec<String> = recent
        .iter()
        .map(|c| format!("{}: {}", non_empty(&c.author).unwrap_or("User"), c.body))
        .collect();
    let mut snippet = format!("{}: {}", preview.code, preview.title);
    if !preview.status.is_empty() {
        snippet.push_str(&format!("\n\nStatus: {}", preview.status));
    }
    if !preview.description.is_empty() {
        snippet.push_str(&format!("\n\n{}", preview.description));
    }
    if !comments.is_empty() {
        snippet.push_str(&format!("\n\nRecent comments:\n{}", comments.join("\n")));
    }
    AttachedContextItem {
        id: format!("linear:{}", preview.code),
        kind: "linear".to_string(),
        ref_id: preview.code.clone(),
        title: format!("{} {}", preview.code, preview.title),
        subtitle: non_empty(&preview.status)
            .unwrap_or("Linear issue")
            .to_string(),
        url: preview.url,
        snippet,
        metadata: Some(json!({
            "status": preview.status,
            "priority": preview.priority,
            "assignee": preview.assignee,
            "labels": preview.labels,
            "title": preview.title,
            "description": preview.description,
        })),
    }
}

fn title_from_item<'a>(item: &'a AttachedContextItem, code: &'a str) -> &'a str {
    let raw = item.title.trim();
    let after_code = if !code.is_empty() && starts_with_ignore_case(raw, code) {
        raw[code.len()..]
            .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '—' | '–' | '-'))
            .trim_end()
    } else {
        ""
    };
    non_empty(after_code).or(non_empty(raw)).unwrap_or(code)
}

/// Items saved before descriptions had their own field only have them in the snippet.
fn description_from_snippet(snippet: &str, code: &str) -> String {
    let heading = format!("{code}:");
    let body: Vec<&str> = snippet
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .enumerate()
        .filter(|(index, paragraph)| {
            let is_heading =
                *index == 0 && !code.is_empty() && starts_with_ignore_case(paragraph, &heading);
            !is_heading
                && !starts_with_ignore_case(paragraph, "Status:")
                && !starts_with_ignore_case(paragraph, "Recent comments:")
        })
        .map(|(_, paragraph)| paragraph)
        .collect();
    body.join("\n\n")
}

pub fn preview_from_context_item(item: &AttachedContextItem) -> LinearIssuePreview {
    let meta = |key: &str| item.metadata.as_ref().and_then(|meta| meta.get(key));
    let meta_text = |key: &str| meta(key).and_then(Value::as_str).map(str::trim);
    let code = non_empty(&item.ref_id)
        .unwrap_or_else(|| item.id.strip_prefix("linear:").unwrap_or(&item.id));

    let title = meta_text("title")
        .and_then(non_empty)
        .unwrap_or_else(|| title_from_item(item, code));
    let status = meta_text("status").and_then(non_empty).unwrap_or_else(|| {
        if item.subtitle == "Linear issue" {
            ""
        } else {
            item.subtitle.trim()
        }
    });
    let priority = match meta("priority") {
        Some(Value::String(text)) => meaningful_priority(text).to_string(),
        Some(Value::Number(number)) if number.as_f64() > Some(0.0) => number.to_string(),
        _ => String::new(),
    };
    LinearIssuePreview {
        code: code.to_string(),
        title: title.to_string(),
        description: meta_text("description").map_or_else(
            || description_from_snippet(&item.snippet, code),
            str::to_string,
        ),
        status: status.to_string(),
        status_type: None,
        priority,
        assignee: meta_text("assignee").unwrap_or_default().to_string(),
        labels: meta("labels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|label| !label.trim().is_empty())
            .map(str::to_string)
            .collect(),
        url: item.url.clone(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TruncatedText {
    pub text: String,
    pub is_truncated: bool,
}

fn normalize_lines(raw: &str) -> String {
    let unix = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(unix.len());
    let mut blank_lines = 0;
    let mut lines = unix.split('\n').peekable();
    while let Some(line) = lines.next() {
        let line = if lines.peek().is_some() {
            line.trim_end_matches([' ', '\t'])
        } else {
            line
        };
        if line.is_empty() {
            blank_lines += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank_lines > 0 { "\n\n" } else { "\n" });
        }
        blank_lines = 0;
        out.push_str(line);
    }
    out.trim().to_string()
}

fn with_ellipsis(cut: &str) -> TruncatedText {
    let kept = cut.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | '-')
    });
    TruncatedText {
        text: format!("{kept}…"),
        is_truncated: true,
    }
}

/// Cuts at the last of `breaks` in `slice`, unless that would lose more than the share kept.
fn cut_at<'a>(slice: &'a str, breaks: &[char], min_units: usize) -> Option<&'a str> {
    let cut = &slice[..slice.rfind(breaks)?];
    (utf16_len(cut) >= min_units).then_some(cut)
}

pub fn truncate_preview_text(raw: &str, max: usize) -> TruncatedText {
    let text = normalize_lines(raw);
    if utf16_len(&text) <= max {
        return TruncatedText {
            text,
            is_truncated: false,
        };
    }
    let slice = utf16_prefix(&text, max);
    with_ellipsis(cut_at(slice, &[' ', '\n'], max * 7 / 10).unwrap_or(slice))
}

/// Cuts on a line where it can, and closes a code block that the cut left open.
pub fn truncate_markdown_preview(raw: &str, max: usize) -> TruncatedText {
    let text = normalize_lines(raw);
    if utf16_len(&text) <= max {
        return TruncatedText {
            text,
            is_truncated: false,
        };
    }
    let slice = utf16_prefix(&text, max);
    let cut = cut_at(slice, &['\n'], max * 6 / 10)
        .or_else(|| cut_at(slice, &[' ', '\n'], max * 7 / 10))
        .unwrap_or(slice)
        .trim_end_matches([' ', '\t'])
        .trim_end_matches('\n');
    match open_fence_closer(cut) {
        Some(closer) => TruncatedText {
            text: format!("{cut}\n{closer}\n\n…"),
            is_truncated: true,
        },
        None => with_ellipsis(cut),
    }
}

struct Fence<'a> {
    /// Blockquote markers before the fence.
    quote: &'a str,
    marker: &'a str,
}

fn trim_blank(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

fn strip_list_marker(text: &str) -> Option<&str> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let after = match digits {
        0 => text.strip_prefix(['-', '*', '+'])?,
        1..=9 => text[digits..].strip_prefix(['.', ')'])?,
        _ => return None,
    };
    let rest = trim_blank(after);
    (rest.len() < after.len()).then_some(rest)
}

fn fence_marker(text: &str) -> Option<&str> {
    let c = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = text.len() - text.trim_start_matches(c).len();
    (len >= 3).then(|| &text[..len])
}

fn open_fence(line: &str) -> Option<Fence<'_>> {
    let mut rest = line;
    while let Some(inner) = trim_blank(rest).strip_prefix('>') {
        rest = inner;
    }
    let quote = &line[..line.len() - rest.len()];
    rest = trim_blank(rest);
    while let Some(item) = strip_list_marker(rest) {
        rest = item;
    }
    let marker = fence_marker(rest)?;
    let info = &rest[marker.len()..];
    (marker.starts_with('~') || !info.contains('`')).then_some(Fence { quote, marker })
}

impl Fence<'_> {
    /// The line without the fence's blockquote markers, or `None` once the quote has ended.
    fn unquote<'l>(&self, line: &'l str) -> Option<&'l str> {
        self.quote
            .matches('>')
            .try_fold(line, |rest, _| trim_blank(rest).strip_prefix('>'))
    }

    fn is_closed_by(&self, content: &str) -> bool {
        let run = content.trim_matches([' ', '\t']);
        run.starts_with(self.marker) && run.trim_start_matches(&self.marker[..1]).is_empty()
    }
}

fn open_fence_closer(text: &str) -> Option<String> {
    let mut open: Option<Fence> = None;
    for line in text.split('\n') {
        open = match open {
            None => open_fence(line),
            Some(fence) => match fence.unquote(line) {
                None => open_fence(line),
                Some(content) if fence.is_closed_by(content) => None,
                Some(_) => Some(fence),
            },
        };
    }
    open.map(|fence| format!("{}{}", fence.quote, fence.marker))
}

/// Email addresses do not trigger.
pub fn match_at_trigger(text: &str, cursor: usize) -> Option<TriggerMatch<'_>> {
    match_trigger(text, cursor, '@', |c| {
        c.is_whitespace() || matches!(c, '(' | '[' | '{')
    })
}

pub fn apply_linear_mention(text: &str, trigger: &TriggerMatch, code: &str) -> TokenEdit {
    replace_trigger(text, trigger, &format!("@{code}"), |c| {
        c.is_whitespace() || matches!(c, ')' | ']' | '}')
    })
}

fn issue_rank(issue: &LinearIssue, query: &str) -> Option<u8> {
    let code = issue_code(issue).to_lowercase();
    let number = code.rsplit_once('-').map_or("", |(_, number)| number);
    let title = issue.title.to_lowercase();
    let contains = |text: &str| text.to_lowercase().contains(query);
    if code == query || number == query {
        Some(0)
    } else if code.starts_with(query) || number.starts_with(query) {
        Some(1)
    } else if code.contains(query) {
        Some(2)
    } else if title.starts_with(query) {
        Some(3)
    } else if title.contains(query) {
        Some(4)
    } else if contains(&issue.status)
        || contains(&issue.labels.join(" "))
        || contains(&issue.assignee)
        || contains(&issue.description)
    {
        Some(5)
    } else {
        None
    }
}

fn issue_key(issue: &LinearIssue) -> String {
    let code = issue_code(issue).trim();
    non_empty(code).unwrap_or(issue.id.trim()).to_lowercase()
}

/// Keeps the server's order among equal matches, and one entry per issue.
pub fn filter_linear_issues<'a>(issues: &'a [LinearIssue], query: &str) -> Vec<&'a LinearIssue> {
    merge_and_rank_linear_issues(issues, &[], query)
}

/// Remote hits are kept even when Linear matched them on comments or word stems, ranked last.
pub fn merge_and_rank_linear_issues<'a>(
    local: &'a [LinearIssue],
    remote: &'a [LinearIssue],
    query: &str,
) -> Vec<&'a LinearIssue> {
    let query = query.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut is_new = |issue: &LinearIssue| {
        let key = issue_key(issue);
        key.is_empty() || seen.insert(key)
    };
    if query.is_empty() {
        return local.iter().filter(|issue| is_new(issue)).collect();
    }
    let remote = remote
        .iter()
        .map(|issue| (issue_rank(issue, &query).unwrap_or(6), issue));
    let local = local
        .iter()
        .filter_map(|issue| Some((issue_rank(issue, &query)?, issue)));
    let mut ranked: Vec<(u8, &LinearIssue)> = remote
        .chain(local)
        .filter(|(_, issue)| is_new(issue))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, issue)| issue).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearIssueUrl {
    pub code: String,
    pub url: String,
}

/// Length of a URL without the punctuation that ends its sentence. Balanced parentheses stay.
fn url_len(raw: &str) -> usize {
    let mut url = raw;
    while let Some(last) = url.chars().next_back() {
        let trims = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '”' | '’' | '>' | ']' => true,
            ')' => url.matches(')').count() > url.matches('(').count(),
            _ => false,
        };
        if !trims {
            break;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
    url.len()
}

fn is_issue_code(text: &str) -> bool {
    text.split_once('-').is_some_and(|(team, number)| {
        team.starts_with(|c: char| c.is_ascii_alphabetic())
            && team.bytes().all(|b| b.is_ascii_alphanumeric())
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

fn parse_web_url(raw: &str) -> Option<Url> {
    Url::parse(raw)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn parse_linear_issue_url(raw: &str) -> Option<LinearIssueUrl> {
    let url = parse_web_url(raw.trim())?;
    if !matches!(url.host_str(), Some("linear.app" | "www.linear.app")) {
        return None;
    }
    let parts: Vec<&str> = url.path().split('/').filter(|p| !p.is_empty()).collect();
    let code_after_issue = |at: usize| {
        let is_issue = parts.get(at)?.eq_ignore_ascii_case("issue");
        parts
            .get(at + 1)
            .filter(|code| is_issue && is_issue_code(code))
    };
    let code = code_after_issue(0)
        .or_else(|| code_after_issue(1))?
        .to_uppercase();
    Some(LinearIssueUrl {
        code,
        url: url.to_string(),
    })
}

/// The next `http(s)://` run from `from`, as a byte range up to whitespace or an angle bracket.
fn next_raw_url(text: &str, from: usize) -> Option<(usize, usize)> {
    let mut at = from;
    while let Some(offset) = text[at..].find(['h', 'H']) {
        at += offset;
        let rest = &text[at..];
        let scheme = ["https://", "http://"]
            .iter()
            .find(|scheme| starts_with_ignore_case(rest, scheme));
        if let Some(scheme) = scheme {
            let len = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
                .unwrap_or(rest.len());
            if len > scheme.len() {
                return Some((at, at + len));
            }
        }
        at += 1;
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplacedIssueUrls {
    pub text: String,
    pub matches: Vec<LinearIssueUrl>,
    pub is_standalone_url: bool,
}

pub fn replace_linear_issue_urls(text: &str) -> ReplacedIssueUrls {
    let mut out = ReplacedIssueUrls::default();
    let mut replaced = 0;
    let mut copied = 0;
    let mut at = 0;
    while let Some((start, end)) = next_raw_url(text, at) {
        at = end;
        let url_end = start + url_len(&text[start..end]);
        let Some(issue) = parse_linear_issue_url(&text[start..url_end]) else {
            continue;
        };
        out.text.push_str(&text[copied..start]);
        out.text.push('@');
        out.text.push_str(&issue.code);
        copied = url_end;
        replaced += 1;
        if !out.matches.iter().any(|known| known.code == issue.code) {
            out.matches.push(issue);
        }
    }
    out.text.push_str(&text[copied..]);
    out.is_standalone_url = replaced == 1 && parse_linear_issue_url(text).is_some();
    out
}

/// Stands in for a pasted issue URL while the issue is fetched.
pub fn pending_linear_context_item(code: &str, url: &str, is_loading: bool) -> AttachedContextItem {
    let code = code.to_uppercase();
    AttachedContextItem {
        id: format!("linear:{code}"),
        kind: "linear".to_string(),
        ref_id: code.clone(),
        title: code.clone(),
        subtitle: if is_loading {
            "Loading…"
        } else {
            "Linear issue"
        }
        .to_string(),
        url: Some(url.to_string()),
        snippet: format!("{code}\n\n{url}"),
        metadata: Some(json!({"title": code, "status": ""})),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RichSegmentKind<'a> {
    Plain,
    Skill(&'a SkillInfo),
    Linear(&'a LinearIssuePreview),
    /// Holds the words between the quotation marks.
    Quote(&'a str),
    /// Holds the address to open.
    Link(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RichSegment<'a> {
    pub text: &'a str,
    pub kind: RichSegmentKind<'a>,
}

fn push_plain<'a>(text: &'a str, out: &mut Vec<RichSegment<'a>>) {
    if !text.is_empty() {
        out.push(RichSegment {
            text,
            kind: RichSegmentKind::Plain,
        });
    }
}

struct ComposerTokens<'a> {
    skills: &'a [SkillInfo],
    issues: &'a [LinearIssuePreview],
}

impl<'a> ComposerTokens<'a> {
    fn find(&self, sigil: u8, name: &str) -> Option<RichSegmentKind<'a>> {
        if sigil == b'/' {
            let skill = self.skills.iter().find(|s| eq_ignore_case(&s.name, name))?;
            Some(RichSegmentKind::Skill(skill))
        } else {
            let issue = self.issues.iter().find(|i| eq_ignore_case(&i.code, name))?;
            Some(RichSegmentKind::Linear(issue))
        }
    }

    fn push_names(&self, text: &'a str, out: &mut Vec<RichSegment<'a>>) {
        let bytes = text.as_bytes();
        let mut copied = 0;
        let mut token_end = 0;
        let mut at = 0;
        while let Some(offset) = text[at..].find(['/', '@']) {
            let start = at + offset;
            let sigil = bytes[start];
            // why: a character that ended the previous token cannot also introduce this one.
            let opens = match text[token_end..start].chars().next_back() {
                None => start == 0,
                Some('(' | '[' | '{') => sigil == b'@',
                Some(c) => c.is_whitespace(),
            };
            let len = text[start + 1..]
                .find(|c: char| c.is_whitespace() || c == char::from(sigil))
                .unwrap_or(text.len() - start - 1);
            if !opens || len == 0 {
                at = start + 1;
                continue;
            }
            let end = start + 1 + len;
            token_end = end;
            at = end;
            if sigil == b'/' && bytes.get(end) == Some(&b'/') {
                continue;
            }
            let raw = &text[start + 1..end];
            let trimmed = raw.trim_end_matches(['.', ',', '!', '?', ';', ':', ')', ']', '}']);
            let found = [raw, trimmed]
                .into_iter()
                .filter(|name| !name.is_empty())
                .find_map(|name| Some((name, self.find(sigil, name)?)));
            let Some((name, kind)) = found else {
                continue;
            };
            push_plain(&text[copied..start], out);
            copied = start + 1 + name.len();
            out.push(RichSegment {
                text: &text[start..copied],
                kind,
            });
        }
        push_plain(&text[copied..], out);
    }

    fn push_links(&self, text: &'a str, out: &mut Vec<RichSegment<'a>>) {
        let mut copied = 0;
        let mut at = 0;
        while let Some((start, end)) = next_raw_url(text, at) {
            at = end;
            let url_end = start + url_len(&text[start..end]);
            let url = &text[start..url_end];
            let Some(parsed) = parse_web_url(url) else {
                continue;
            };
            self.push_names(&text[copied..start], out);
            out.push(RichSegment {
                text: url,
                kind: RichSegmentKind::Link(parsed.to_string()),
            });
            copied = url_end;
        }
        self.push_names(&text[copied..], out);
    }
}

fn next_quote(text: &str, from: usize) -> Option<(usize, &str)> {
    let mut at = from;
    while let Some(offset) = text[at..].find('“') {
        let start = at + offset;
        let inner = &text[start + '“'.len_utf8()..];
        if let Some(len) = inner.find(['”', '\n']) {
            if len > 0 && inner[len..].starts_with('”') {
                return Some((start, &inner[..len]));
            }
        }
        at = start + '“'.len_utf8();
    }
    None
}

/// Splits a message into text, “quotes”, links, known `/skills` and known `@ISSUE` mentions.
pub fn tokenize_composer_text<'a>(
    text: &'a str,
    skills: &'a [SkillInfo],
    issues: &'a [LinearIssuePreview],
) -> Vec<RichSegment<'a>> {
    let tokens = ComposerTokens { skills, issues };
    let mut out = Vec::new();
    let mut cursor = 0;
    while let Some((start, quote)) = next_quote(text, cursor) {
        tokens.push_links(&text[cursor..start], &mut out);
        cursor = start + '“'.len_utf8() + quote.len() + '”'.len_utf8();
        out.push(RichSegment {
            text: &text[start..cursor],
            kind: RichSegmentKind::Quote(quote),
        });
    }
    tokens.push_links(&text[cursor..], &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::LinearComment;

    fn issue(code: &str, title: &str, description: &str, status: &str) -> LinearIssue {
        LinearIssue {
            id: format!("uuid-{code}"),
            identifier: code.to_string(),
            title: title.to_string(),
            description: description.to_string(),
            status: status.to_string(),
            ..LinearIssue::default()
        }
    }

    fn sample_issues() -> [LinearIssue; 3] {
        [
            LinearIssue {
                priority: "High".to_string(),
                assignee: "Leon Dixon".to_string(),
                labels: vec!["auth".to_string(), "backend".to_string()],
                url: "https://linear.app/acme/issue/ENG-101".to_string(),
                ..issue(
                    "ENG-101",
                    "Fix OAuth token refresh race condition",
                    "When two concurrent requests hit an expired access token, both attempt to refresh and the second fails with 401.",
                    "In Progress",
                )
            },
            LinearIssue {
                priority: "Medium".to_string(),
                assignee: "Sam Patel".to_string(),
                labels: vec!["ui".to_string()],
                url: "https://linear.app/acme/issue/ENG-204".to_string(),
                ..issue(
                    "ENG-204",
                    "Add keyboard navigation to command palette",
                    "Support ArrowUp/ArrowDown and Enter inside the modal list.",
                    "Todo",
                )
            },
            LinearIssue {
                priority: "No priority".to_string(),
                url: "https://linear.app/acme/issue/DES-14".to_string(),
                ..issue("DES-14", "Polish empty state illustrations", "", "In Review")
            },
        ]
    }

    fn plan_skill() -> [SkillInfo; 1] {
        [SkillInfo {
            name: "plan".to_string(),
            ..SkillInfo::default()
        }]
    }

    fn codes<'a>(issues: &[&'a LinearIssue]) -> Vec<&'a str> {
        issues.iter().map(|i| i.identifier.as_str()).collect()
    }

    fn matched(query: &str, start: usize, end: usize) -> Option<TriggerMatch<'_>> {
        Some(TriggerMatch { query, start, end })
    }

    /// Writes segments compactly: `kind:text`.
    fn segments(text: &str, skills: &[SkillInfo], issues: &[LinearIssuePreview]) -> Vec<String> {
        let segments = tokenize_composer_text(text, skills, issues);
        let joined: String = segments.iter().map(|s| s.text).collect();
        assert_eq!(joined, text);
        segments
            .iter()
            .map(|segment| {
                let kind = match &segment.kind {
                    RichSegmentKind::Plain => "text".to_string(),
                    RichSegmentKind::Skill(skill) => format!("skill {}", skill.name),
                    RichSegmentKind::Linear(issue) => format!("issue {}", issue.code),
                    RichSegmentKind::Quote(quote) => format!("quote {quote}"),
                    RichSegmentKind::Link(href) => format!("link {href}"),
                };
                format!("{kind}:{}", segment.text)
            })
            .collect()
    }

    #[test]
    fn an_at_sign_triggers_at_word_starts_and_after_opening_brackets() {
        assert_eq!(match_at_trigger("@", 1), matched("", 0, 1));
        assert_eq!(match_at_trigger("check @ENG", 10), matched("ENG", 6, 10));
        assert_eq!(match_at_trigger("line 1\n@101", 11), matched("101", 7, 11));
        assert_eq!(match_at_trigger("see (@ENG", 9), matched("ENG", 5, 9));
        assert_eq!(match_at_trigger("ref [@", 6), matched("", 5, 6));
        assert_eq!(match_at_trigger("{@101", 5), matched("101", 1, 5));
    }

    #[test]
    fn emails_and_finished_mentions_do_not_trigger() {
        assert_eq!(match_at_trigger("user@example.com", 16), None);
        assert_eq!(match_at_trigger("foo@bar", 7), None);
        assert_eq!(match_at_trigger("@ENG-101 ", 9), None);
        assert_eq!(match_at_trigger("hello world", 11), None);
    }

    #[test]
    fn identifier_matches_rank_first() {
        let issues = sample_issues();
        let find = |query| codes(&filter_linear_issues(&issues, query));
        assert_eq!(find(""), ["ENG-101", "ENG-204", "DES-14"]);
        assert_eq!(find("101"), ["ENG-101"]);
        assert_eq!(find("eng-2"), ["ENG-204"]);
        assert_eq!(find("oauth"), ["ENG-101"]);
        assert_eq!(find("401"), ["ENG-101"]);
        assert_eq!(find("in review"), ["DES-14"]);
    }

    #[test]
    fn repeated_issues_show_once() {
        let [first, second, third] = sample_issues();
        let combined = [first.clone(), first, second, third];
        assert_eq!(
            codes(&filter_linear_issues(&combined, "eng")),
            ["ENG-101", "ENG-204"]
        );
        assert_eq!(
            codes(&filter_linear_issues(&combined, "")),
            ["ENG-101", "ENG-204", "DES-14"]
        );
    }

    #[test]
    fn server_hits_are_kept_and_ranked_after_direct_matches() {
        let local = sample_issues();
        let remote = [
            issue(
                "ABC-700",
                "Update marketing footer links",
                "Footer link cleanup",
                "Todo",
            ),
            issue(
                "ABC-644",
                "Let visitors submit contact requests and receive confirmation",
                "Visitors must be able to submit a contact request.",
                "In Progress",
            ),
        ];
        for query in ["abc-644", "contact"] {
            assert_eq!(
                codes(&merge_and_rank_linear_issues(&local, &remote, query)),
                ["ABC-644", "ABC-700"]
            );
        }
    }

    #[test]
    fn fresh_server_data_replaces_the_cached_copy() {
        let local = sample_issues();
        let fresh = [LinearIssue {
            status: "Done".to_string(),
            ..local[0].clone()
        }];
        let merged = merge_and_rank_linear_issues(&local, &fresh, "eng-101");
        assert_eq!(codes(&merged), ["ENG-101"]);
        assert_eq!(merged[0].status, "Done");
    }

    #[test]
    fn choosing_an_issue_replaces_the_token() {
        let apply = |text: &str, cursor| {
            let trigger = match_at_trigger(text, cursor).unwrap();
            let edit = apply_linear_mention(text, &trigger, "ENG-101");
            (edit.text, edit.cursor)
        };
        assert_eq!(
            apply("Look at @eng", 12),
            ("Look at @ENG-101 ".to_string(), 17)
        );
        assert_eq!(
            apply("Look at @eng please", 12),
            ("Look at @ENG-101 please".to_string(), 16)
        );
        assert_eq!(apply("See (@eng)", 9), ("See (@ENG-101)".to_string(), 13));
    }

    #[test]
    fn short_text_is_only_tidied() {
        let kept = |raw, text: &str| {
            assert_eq!(
                truncate_preview_text(raw, 100),
                TruncatedText {
                    text: text.to_string(),
                    is_truncated: false
                }
            );
        };
        kept("", "");
        kept("   \n\n  ", "");
        kept("Line 1\n\n\n\nLine 2", "Line 1\n\nLine 2");
        kept("a  \r\nb\rc", "a\nb\nc");
    }

    #[test]
    fn long_text_is_cut_at_a_word() {
        let long = "This is a very long Linear issue description that explains all the reproduction steps, stack traces, database queries, and edge cases.";
        let cut = truncate_preview_text(long, 80);
        assert!(cut.is_truncated);
        assert_eq!(
            cut.text,
            "This is a very long Linear issue description that explains all the reproduction…"
        );
        let emoji = truncate_preview_text(&"😀".repeat(20), 5);
        assert_eq!(emoji.text, "😀😀…");
    }

    #[test]
    fn short_markdown_is_kept_as_it_is() {
        let markdown = "## Why\n\nKeep **dashboards** usable and _retry_ failed `imports`.\n\n- Keep cards visible\n- See [docs](https://example.com/docs)";
        assert_eq!(
            truncate_markdown_preview(markdown, 500),
            TruncatedText {
                text: markdown.to_string(),
                is_truncated: false
            }
        );
    }

    #[test]
    fn cutting_markdown_closes_an_open_code_block() {
        let markdown = "## Repro\n\n```ts\nconst firstLine = \"hello\";\nconst secondLine = \"world\";\nconst thirdLine = \"should be cut off\";\n```\n\nTrailing paragraph.";
        assert_eq!(
            truncate_markdown_preview(markdown, 65).text,
            "## Repro\n\n```ts\nconst firstLine = \"hello\";\n```\n\n…"
        );
    }

    #[test]
    fn only_a_fence_left_open_needs_closing() {
        assert_eq!(open_fence_closer("```\na\n```\ntext"), None);
        assert_eq!(open_fence_closer("~~~~\na\n~~~"), Some("~~~~".into()));
        assert_eq!(open_fence_closer("> ```\n> a"), Some(">```".into()));
        assert_eq!(open_fence_closer("> ```\n> a\nout"), None);
        assert_eq!(open_fence_closer("- 1. ```js\na"), Some("```".into()));
        assert_eq!(open_fence_closer("```inline``` text"), None);
    }

    #[test]
    fn a_context_item_round_trips_its_preview() {
        let [first, ..] = sample_issues();
        let item = linear_context_item(&first);
        assert_eq!(item.id, "linear:ENG-101");
        assert_eq!(item.kind, "linear");
        assert_eq!(item.ref_id, "ENG-101");
        assert_eq!(item.title, "ENG-101 Fix OAuth token refresh race condition");
        assert_eq!(preview_from_context_item(&item), issue_preview(&first));
    }

    #[test]
    fn the_snippet_carries_the_last_three_comments() {
        let comment = |author: &str, body: &str| LinearComment {
            author: author.to_string(),
            body: body.to_string(),
            ..LinearComment::default()
        };
        let commented = LinearIssue {
            comments: vec![
                comment("A", "1"),
                comment("B", "2"),
                comment("", "3"),
                comment("D", "4"),
            ],
            ..issue("ENG-1", "T", "Body", "Todo")
        };
        assert_eq!(
            linear_context_item(&commented).snippet,
            "ENG-1: T\n\nStatus: Todo\n\nBody\n\nRecent comments:\nB: 2\nUser: 3\nD: 4"
        );
    }

    #[test]
    fn older_items_take_their_description_from_the_snippet() {
        let preview = preview_from_context_item(&AttachedContextItem {
            id: "linear:ENG-99".to_string(),
            kind: "linear".to_string(),
            ref_id: "ENG-99".to_string(),
            title: "ENG-99 Legacy persisted ticket".to_string(),
            subtitle: "Todo".to_string(),
            url: Some("https://linear.app/acme/issue/ENG-99".to_string()),
            snippet: "ENG-99: Legacy persisted ticket\n\nStatus: Todo\n\nInvestigate memory spike on startup.\n\nRecent comments:\nAlex: Repro confirmed.".to_string(),
            metadata: Some(json!({"status": "Todo", "priority": "Low", "assignee": "Alex"})),
        });
        assert_eq!(preview.code, "ENG-99");
        assert_eq!(preview.title, "Legacy persisted ticket");
        assert_eq!(preview.description, "Investigate memory spike on startup.");
        assert_eq!(preview.status, "Todo");
        assert_eq!(preview.assignee, "Alex");
    }

    #[test]
    fn no_priority_is_left_out() {
        let [_, _, third] = sample_issues();
        let preview = issue_preview(&third);
        assert_eq!(preview.priority, "");
        assert_eq!(preview.status, "In Review");
    }

    #[test]
    fn skills_and_mentions_are_found_beside_punctuation() {
        let [first, second, _] = sample_issues();
        let previews = [issue_preview(&first), issue_preview(&second)];
        assert_eq!(
            segments(
                "/plan investigate @ENG-101, then ignore user@ENG-101.com and @UNKNOWN",
                &plan_skill(),
                &previews
            ),
            [
                "skill plan:/plan",
                "text: investigate ",
                "issue ENG-101:@ENG-101",
                "text:, then ignore user@ENG-101.com and @UNKNOWN"
            ]
        );
        assert_eq!(
            segments("See @eng-204 and (@ENG-204).", &[], &previews),
            [
                "text:See ",
                "issue ENG-204:@eng-204",
                "text: and (",
                "issue ENG-204:@ENG-204",
                "text:)."
            ]
        );
    }

    #[test]
    fn quotes_hide_what_is_inside_them() {
        let previews = [issue_preview(&sample_issues()[0])];
        assert_eq!(
            segments(
                "“Run /plan on @ENG-101…” agree, check @ENG-101\n“Second quote” /plan it",
                &plan_skill(),
                &previews
            ),
            [
                "quote Run /plan on @ENG-101…:“Run /plan on @ENG-101…”",
                "text: agree, check ",
                "issue ENG-101:@ENG-101",
                "text:\n",
                "quote Second quote:“Second quote”",
                "text: ",
                "skill plan:/plan",
                "text: it"
            ]
        );
        assert_eq!(
            segments("“Truncated passage…” Correct", &[], &[]),
            [
                "quote Truncated passage…:“Truncated passage…”",
                "text: Correct"
            ]
        );
        assert_eq!(segments("“open\n” x", &[], &[]), ["text:“open\n” x"]);
    }

    #[test]
    fn links_leave_out_the_punctuation_around_them() {
        let previews = [issue_preview(&sample_issues()[0])];
        assert_eq!(
            segments(
                "Check https://example.com/docs?tab=1, (https://en.wikipedia.org/wiki/Foo_(bar)), and @ENG-101 with /plan.",
                &plan_skill(),
                &previews
            ),
            [
                "text:Check ",
                "link https://example.com/docs?tab=1:https://example.com/docs?tab=1",
                "text:, (",
                "link https://en.wikipedia.org/wiki/Foo_(bar):https://en.wikipedia.org/wiki/Foo_(bar)",
                "text:), and ",
                "issue ENG-101:@ENG-101",
                "text: with ",
                "skill plan:/plan",
                "text:."
            ]
        );
        assert_eq!(
            segments(
                "See https://example.com/@ENG-101/plan now",
                &plan_skill(),
                &previews
            ),
            [
                "text:See ",
                "link https://example.com/@ENG-101/plan:https://example.com/@ENG-101/plan",
                "text: now"
            ]
        );
        assert_eq!(
            segments("https://example.com", &[], &[]),
            ["link https://example.com/:https://example.com"]
        );
    }

    #[test]
    fn reads_the_code_from_issue_urls() {
        for (raw, code) in [
            ("https://linear.app/acme/issue/ABC-893", "ABC-893"),
            (
                "https://linear.app/acme/issue/abc-893/some-slug-title#comment-123",
                "ABC-893",
            ),
            ("https://linear.app/issue/ENG-42?view=full", "ENG-42"),
        ] {
            assert_eq!(
                parse_linear_issue_url(raw),
                Some(LinearIssueUrl {
                    code: code.to_string(),
                    url: raw.to_string()
                })
            );
        }
        for raw in [
            "https://linear.app/acme/project/roadmap-abc",
            "https://linear.app/acme/team/ABC/active",
            "https://github.com/org/repo/issues/123",
            "not a url",
        ] {
            assert_eq!(parse_linear_issue_url(raw), None);
        }
    }

    #[test]
    fn pasted_issue_urls_become_mentions() {
        let found = |url: &str| {
            vec![LinearIssueUrl {
                code: "ABC-893".to_string(),
                url: url.to_string(),
            }]
        };
        assert_eq!(
            replace_linear_issue_urls("https://linear.app/acme/issue/ABC-893"),
            ReplacedIssueUrls {
                text: "@ABC-893".to_string(),
                matches: found("https://linear.app/acme/issue/ABC-893"),
                is_standalone_url: true,
            }
        );
        assert_eq!(
            replace_linear_issue_urls(
                "Look at (https://linear.app/acme/issue/ABC-893/fix-bug) and https://example.com/docs and https://linear.app/acme/issue/abc-893."
            ),
            ReplacedIssueUrls {
                text: "Look at (@ABC-893) and https://example.com/docs and @ABC-893.".to_string(),
                matches: found("https://linear.app/acme/issue/ABC-893/fix-bug"),
                is_standalone_url: false,
            }
        );
        assert_eq!(
            replace_linear_issue_urls("nothing here"),
            ReplacedIssueUrls {
                text: "nothing here".to_string(),
                ..ReplacedIssueUrls::default()
            }
        );
    }

    #[test]
    fn a_pending_item_says_it_is_loading() {
        let url = "https://linear.app/acme/issue/ABC-893";
        let loading = pending_linear_context_item("abc-893", url, true);
        assert_eq!(loading.id, "linear:ABC-893");
        assert_eq!(loading.title, "ABC-893");
        assert_eq!(loading.subtitle, "Loading…");
        assert_eq!(loading.url.as_deref(), Some(url));
        let settled = pending_linear_context_item("ABC-893", url, false);
        assert_eq!(settled.subtitle, "Linear issue");
    }
}
