use super::{char_at, char_before, regex, ImageKeys};
use fancy_regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLink {
    pub href: String,
    pub path: String,
    pub line_start: Option<u32>,
    pub line_end: Option<u32>,
}

impl FileLink {
    fn new(href: &str, path: &str, (line_start, line_end): LineRange) -> Self {
        Self {
            href: href.to_string(),
            path: path.to_string(),
            line_start,
            line_end,
        }
    }

    pub fn basename(&self) -> &str {
        basename(&self.path)
    }

    /// The full path with its line range, as shown in a tooltip.
    pub fn title(&self) -> String {
        match (self.line_start, self.line_end) {
            (Some(start), Some(end)) => format!("{}:{start}-{end}", self.path),
            (Some(start), None) => format!("{}:{start}", self.path),
            _ => self.path.clone(),
        }
    }
}

type LineRange = (Option<u32>, Option<u32>);

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(path)
}

pub(super) fn has_control_chars(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_control())
}

pub(super) fn has_scheme(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

pub(super) fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

pub(super) fn is_http(s: &str) -> bool {
    starts_with_ci(s, "http://") || starts_with_ci(s, "https://")
}

/// `None` when an escape is malformed or the bytes are not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

pub(super) fn decode_path(s: &str) -> String {
    percent_decode(s).unwrap_or_else(|| s.to_string())
}

fn parse_line_range(spec: &str) -> LineRange {
    let strip = |s: &str| -> Option<u32> {
        let digits = s.strip_prefix(['L', 'l']).unwrap_or(s);
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())
            .flatten()
    };
    let (start, end) = match spec.split_once('-') {
        Some((a, b)) => match (strip(a), strip(b)) {
            (Some(a), Some(b)) => (a, Some(b)),
            _ => return (None, None),
        },
        None => match strip(spec) {
            Some(a) => (a, None),
            None => return (None, None),
        },
    };
    if start == 0 {
        return (None, None);
    }
    match end.filter(|&e| e > 0) {
        Some(end) => (Some(start.min(end)), Some(start.max(end))),
        None => (Some(start), None),
    }
}

static COLON_RANGE_RE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^(.+\.[a-z0-9_+-]{1,16}):([0-9]+(?:-[0-9]+)?)$"));

fn split_colon_range(path: &str) -> (&str, LineRange) {
    match COLON_RANGE_RE.captures(path).ok().flatten() {
        Some(c) => (
            c.get(1).map_or(path, |m| m.as_str()),
            parse_line_range(&c[2]),
        ),
        None => (path, (None, None)),
    }
}

fn split_fragment(href: &str) -> (&str, &str) {
    href.split_once('#').unwrap_or((href, ""))
}

fn pick_range(fragment: &str, colon: LineRange) -> LineRange {
    let range = parse_line_range(fragment);
    if range.0.is_some() {
        range
    } else {
        colon
    }
}

pub fn parse_file_link_href(raw: &str) -> Option<FileLink> {
    let href = raw.trim();
    if !starts_with_ci(href, "file://") || has_control_chars(href) || href.contains(['<', '>']) {
        return None;
    }
    let (before_hash, fragment) = split_fragment(href);
    let mut path = before_hash.split('?').next()?.get("file://".len()..)?;
    if starts_with_ci(path, "localhost/") {
        path = &path["localhost".len()..];
    }
    if !path.starts_with('/') {
        return None;
    }
    let (path, colon) = split_colon_range(path);
    let decoded = decode_path(path);
    if has_control_chars(&decoded) || decoded.contains(['<', '>']) {
        return None;
    }
    Some(FileLink::new(href, &decoded, pick_range(fragment, colon)))
}

const EXTENSIONLESS_FILES: [&str; 16] = [
    "dockerfile",
    "makefile",
    "gnumakefile",
    "justfile",
    "procfile",
    "gemfile",
    "rakefile",
    "brewfile",
    "vagrantfile",
    "license",
    "licence",
    "readme",
    "changelog",
    "authors",
    "notice",
    "codeowners",
];

fn is_extension(ext: &str) -> bool {
    (1..=16).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
        && ext.contains(|c: char| c.is_ascii_alphabetic())
}

fn looks_like_file_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.ends_with(['/', '\\']) {
        return false;
    }
    let base = basename(trimmed);
    if base == "." || base == ".." {
        return false;
    }
    let lower = base.to_lowercase();
    if EXTENSIONLESS_FILES.contains(&lower.as_str()) || lower.starts_with("dockerfile.") {
        return true;
    }
    if base.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && is_extension(ext)) {
        return true;
    }
    if base.starts_with('.') && base.len() > 1 && !base.starts_with("..") {
        return true;
    }
    ["./", "../", "/", "~/"].iter().any(|p| trimmed.starts_with(p))
}

/// Parses a link target that is a local path, such as `src/App.svelte#L10-L25` or `README.md:12`.
/// Anything with a URL scheme, a protocol-relative URL or a plain word is rejected.
pub fn parse_relative_file_href(raw: &str) -> Option<FileLink> {
    let clean = raw.trim();
    if clean.is_empty()
        || has_control_chars(clean)
        || clean.contains(['<', '>'])
        || clean.starts_with(['#', '?'])
        || clean.starts_with("//")
    {
        return None;
    }
    let (before_hash, fragment) = split_fragment(clean);
    let (path, colon) = split_colon_range(before_hash);
    if has_scheme(path) {
        return None;
    }
    let decoded = decode_path(path);
    if has_control_chars(&decoded)
        || decoded.contains(['<', '>'])
        || has_scheme(&decoded)
        || decoded.starts_with("//")
        || !looks_like_file_path(&decoded)
    {
        return None;
    }
    Some(FileLink::new(clean, &decoded, pick_range(fragment, colon)))
}

fn is_md_path_char(c: char) -> bool {
    c.is_alphanumeric() || "_.@+-".contains(c)
}

fn is_md_path(path: &str) -> bool {
    let rest = ["~/", "../", "./", "/"]
        .iter()
        .find_map(|p| path.strip_prefix(p))
        .unwrap_or(path);
    let name = rest.rsplit('/').next().unwrap_or(rest);
    let has_md_ext = name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && ["md", "markdown", "mdx"].iter().any(|e| ext.eq_ignore_ascii_case(e))
    });
    has_md_ext && rest.split('/').all(|s| !s.is_empty() && s.chars().all(is_md_path_char))
}

/// Length of a `#L10-L20` or `:10-20` suffix at the start of `s`.
fn line_suffix_len(s: &str) -> usize {
    static SUFFIX_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?i:#L?[0-9]+(?:-L?[0-9]+)?|:[0-9]+(?:-[0-9]+)?)"));
    SUFFIX_RE.find(s).ok().flatten().map_or(0, |m| m.end())
}

/// Parses a bare `.md`, `.markdown` or `.mdx` path with an optional line suffix and nothing else.
pub fn parse_markdown_path_ref(raw: &str) -> Option<FileLink> {
    let clean = raw.trim();
    let split = clean.find(['#', ':']).unwrap_or(clean.len());
    let (path, suffix) = clean.split_at(split);
    if !is_md_path(path) || line_suffix_len(suffix) != suffix.len() {
        return None;
    }
    let range = parse_line_range(suffix.get(1..).unwrap_or_default());
    Some(FileLink::new(clean, path, range))
}

/// Replaces bare Markdown paths in prose.
pub(super) fn replace_bare_md_paths(text: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    if !text.to_ascii_lowercase().contains(".m") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut at = 0;
    while at < text.len() {
        let is_path_start = |c: char| is_md_path_char(c) || c == '/' || c == '~';
        let boundary =
            char_before(text, at).is_none_or(|c| c.is_whitespace() || "([*'".contains(c));
        let Some(c) = char_at(text, at) else { break };
        if !boundary || !is_path_start(c) {
            at += c.len_utf8();
            continue;
        }
        let run = text[at..]
            .char_indices()
            .find(|&(i, c)| !(is_md_path_char(c) || c == '/' || (i == 0 && c == '~')))
            .map_or(text.len(), |(i, _)| at + i);
        match md_path_match(text, at, run).and_then(|end| f(&text[at..end]).map(|r| (end, r))) {
            Some((end, replacement)) => {
                out.push_str(&text[cursor..at]);
                out.push_str(&replacement);
                cursor = end;
                at = end;
            }
            None => at = run.max(at + c.len_utf8()),
        }
    }
    out.push_str(&text[cursor..]);
    out
}

fn md_path_match(text: &str, start: usize, run_end: usize) -> Option<usize> {
    let ends_cleanly = |end: usize| {
        let mut rest = text[end..].chars();
        match rest.next() {
            Some(c) if c.is_alphanumeric() || "_/-".contains(c) => false,
            Some('.') => !rest.next().is_some_and(char::is_alphanumeric),
            _ => true,
        }
    };
    let run = &text[start..run_end];
    let lower = run.to_ascii_lowercase();
    lower.rmatch_indices(".m").find_map(|(dot, _)| {
        [".markdown", ".mdx", ".md"].iter().find_map(|ext| {
            let end = dot + ext.len();
            if !lower[dot..].starts_with(ext) || !is_md_path(&run[..end]) {
                return None;
            }
            let end = start + end;
            let with_suffix = end + line_suffix_len(&text[end..]);
            [with_suffix, end].into_iter().find(|&e| ends_cleanly(e))
        })
    })
}

const BARE_FILE: &str = "file:///";

static FILE_EXT_END_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\.[a-z][a-z0-9_+-]{0,15}(?:#L?[0-9]+(?:-L?[0-9]+)?|:[0-9]+(?:-[0-9]+)?)?$")
});

fn ends_in_file_extension(s: &str) -> bool {
    // why: only the last segment matters, and it keeps the search short on long runs.
    let tail = s.rfind('.').map_or("", |i| &s[i..]);
    FILE_EXT_END_RE.is_match(tail).unwrap_or(false)
}

fn trim_file_punct(s: &str) -> &str {
    s.trim_end_matches(|c| ".,;:!?*_~\">".contains(c))
}

/// Replaces bare `file:///` URLs, reading across single spaces while the path is clearly not
/// finished (`…/Application Support/…/file.ts`).
pub(super) fn replace_bare_file_urls(text: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let lower = text.to_ascii_lowercase();
    if !lower.contains(BARE_FILE) {
        return text.to_string();
    }
    let is_delim = |c: char| c.is_whitespace() || "<>\"'()\u{FDD0}".contains(c);
    let chunk_end =
        |from: usize| text[from..].find(is_delim).map_or(text.len(), |i| from + i);
    let mut out = String::new();
    let mut cursor = 0;
    let mut from = 0;
    while let Some(start) = lower[from..].find(BARE_FILE).map(|i| from + i) {
        from = start + BARE_FILE.len();
        if char_before(text, start).is_some_and(|c| !c.is_whitespace() && !"(>*_~\"<".contains(c)) {
            continue;
        }
        let mut end = chunk_end(from);
        while text[end..].starts_with(' ') {
            if ends_in_file_extension(trim_file_punct(&text[start..end])) {
                break;
            }
            let next_end = chunk_end(end + 1);
            let raw = &text[end + 1..next_end];
            let next = trim_file_punct(raw);
            if next.is_empty()
                || has_scheme(next)
                || (!next.contains('/') && !ends_in_file_extension(next))
            {
                break;
            }
            end = next_end;
            if raw != next {
                break;
            }
        }
        let url = trim_file_punct(&text[start..end]);
        if url.len() <= BARE_FILE.len() {
            continue;
        }
        if let Some(replacement) = f(url) {
            out.push_str(&text[cursor..start]);
            out.push_str(&replacement);
            cursor = start + url.len();
            from = cursor;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

fn trim_bare_url(raw: &str) -> &str {
    let trimmed = raw.trim_end_matches(|c| ".,:;!?*_~".contains(c));
    match trimmed.strip_suffix(']') {
        Some(rest) if !trimmed.contains('[') => trim_bare_url(rest),
        _ => trimmed,
    }
}

fn bare_url_end(text: &str, mut at: usize) -> usize {
    while let Some(c) = char_at(text, at) {
        let rest = &text[at..];
        if c == '(' {
            let Some(close) = rest[1..].find(|c: char| c.is_whitespace() || "()<>\u{FDD0}".contains(c)) else {
                break;
            };
            if !rest[1 + close..].starts_with(')') {
                break;
            }
            at += close + 2;
        } else if rest.starts_with("\u{FDD0}E") {
            let Some(close) = rest.find('\u{FDD1}') else { break };
            at += close + '\u{FDD1}'.len_utf8();
        } else if c.is_whitespace()
            || "<>\"')\u{FDD0}\u{FDD1}".contains(c)
            || rest.starts_with("**")
            || rest.starts_with("~~")
        {
            break;
        } else {
            at += c.len_utf8();
        }
    }
    at
}

pub(super) fn replace_bare_urls(text: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut from = 0;
    while let Some(start) = text[from..].find("http").map(|i| from + i) {
        from = start + 4;
        let Some(scheme) = ["https://", "http://"].iter().find(|s| text[start..].starts_with(**s))
        else {
            continue;
        };
        if char_before(text, start).is_some_and(|c| c.is_alphanumeric() || "/=.@-".contains(c)) {
            continue;
        }
        let body = start + scheme.len();
        let end = bare_url_end(text, body);
        from = end.max(from);
        let url = trim_bare_url(&text[start..end]);
        if url.trim_end_matches('/').ends_with(':') {
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str(&f(url));
        cursor = start + url.len();
    }
    out.push_str(&text[cursor..]);
    out
}

/// Host of an http(s) URL without `www.`.
pub(super) fn external_domain(href: &str) -> Option<String> {
    if !is_http(href) {
        return None;
    }
    let authority = href.split_once("//")?.1.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_string())
}

/// Labels that only point at a source (`[1]`, `[source]`, the URL or its domain).
pub(super) fn is_citation_label(label: &str, href: &str, domain: &str) -> bool {
    let plain = label.trim();
    let plain = plain.strip_prefix('[').unwrap_or(plain);
    let plain = plain.strip_suffix(']').unwrap_or(plain);
    let number = plain.strip_prefix('^').unwrap_or(plain);
    if (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let lower = plain.to_lowercase();
    let word = lower.strip_suffix('s').unwrap_or(&lower);
    ["source", "link", "ref", "citation"].contains(&word)
        || plain.strip_suffix('/').unwrap_or(plain) == href.strip_suffix('/').unwrap_or(href)
        || lower.strip_prefix("www.").unwrap_or(&lower) == domain
}

pub(super) fn is_status_ref(target: &str) -> bool {
    static STATUS_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^(?:otask_[A-Za-z0-9_-]+|[A-Z][A-Z0-9]{1,9}-[0-9]{1,9})$")
    });
    STATUS_RE.is_match(target).unwrap_or(false)
}

pub(super) fn is_artifact_target(target: &str) -> bool {
    static ARTIFACT_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:oart_[A-Za-z0-9_-]+|[a-z0-9][a-z0-9-]{0,39})$"));
    ARTIFACT_RE.is_match(target).unwrap_or(false)
}

fn image_destination(raw: &str) -> &str {
    let dest = raw.trim();
    if let Some(inner) = dest.strip_prefix('<').and_then(|d| d.strip_suffix('>')) {
        return inner.trim();
    }
    for quote in ['"', '\''] {
        if let Some(at) = dest.find(&format!(" {quote}")) {
            if at > 0 && dest.ends_with(quote) {
                return dest[..at].trim();
            }
        }
    }
    dest
}

const UNSAFE_SRC: [char; 4] = ['"', '\'', '<', '>'];

pub(super) fn sanitize_image_src(
    raw: &str,
    base_url: Option<&str>,
    resolve: Option<&ImageKeys>,
) -> Option<String> {
    static DATA_IMAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^(?i:data:image/(?:png|jpe?g|gif|webp|avif|bmp|ico);base64,)[A-Za-z0-9+/=]+$")
    });
    let is_safe = |s: &str| !has_control_chars(s) && !s.contains(UNSAFE_SRC);
    let src = image_destination(raw);
    if src.is_empty() || !is_safe(src) {
        return None;
    }
    let has_space = src.contains(char::is_whitespace);
    if is_http(src) {
        return (!has_space).then(|| src.to_string());
    }
    if DATA_IMAGE_RE.is_match(src).unwrap_or(false) {
        return Some(src.to_string());
    }
    if src.starts_with("/preview/") && !src.contains("..") && !has_space {
        let origin = base_url.filter(|b| is_http(b)).map(|base| {
            let host = base.find("//").map_or(0, |i| i + 2);
            base[host..].find('/').map_or(base, |i| &base[..host + i])
        });
        return Some(format!("{}{src}", origin.unwrap_or_default()));
    }
    if let Some(resolve) = resolve {
        if starts_with_ci(src, "file://") {
            return resolve(&parse_file_link_href(src)?.path).filter(|s| is_safe(s));
        }
        if !has_scheme(src) && !src.starts_with("//") {
            let decoded = decode_path(src);
            if is_safe(&decoded) {
                if let Some(resolved) = resolve(&decoded).filter(|s| is_safe(s)) {
                    return Some(resolved);
                }
            }
        }
    }
    if has_space || has_scheme(src) || src.starts_with('/') || src.split('/').any(|s| s == "..") {
        return None;
    }
    Some(match base_url {
        Some(base) => format!(
            "{}/{}",
            base.strip_suffix('/').unwrap_or(base),
            src.strip_prefix("./").unwrap_or(src)
        ),
        None => src.to_string(),
    })
}
