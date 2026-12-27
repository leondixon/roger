use super::slash_skills::{match_trigger, replace_trigger, TokenEdit, TriggerMatch};
use super::text::{eq_ignore_case, non_empty, starts_with_ignore_case, utf16_len, utf16_prefix};
use roger_protocol::{AttachedContextItem, LinearIssue, SkillInfo};
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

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

/// why: items saved before descriptions had their own field only have them in the snippet.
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

pub fn filter_linear_issues<'a>(issues: &'a [LinearIssue], query: &str) -> Vec<&'a LinearIssue> {
    merge_and_rank_linear_issues(issues, &[], query)
}

/// why: remote hits may have matched on comments or word stems, so they are kept but ranked last.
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
    Quote(&'a str),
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
