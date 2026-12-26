use crate::highlight::{highlight_line, Language, LineTokens};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffLineKind {
    FileHeader,
    Hunk,
    Added,
    Removed,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

pub fn parse_unified_diff(input: &str) -> Vec<DiffLine> {
    let lines: Vec<&str> = input
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut out = Vec::with_capacity(lines.len());
    let mut in_hunk = false;
    let mut old_cursor: Option<u32> = None;
    let mut new_cursor: Option<u32> = None;

    for (idx, &line) in lines.iter().enumerate() {
        if line.is_empty() && idx + 1 == lines.len() {
            break;
        }

        if is_explicit_file_header(line) {
            in_hunk = false;
            old_cursor = None;
            new_cursor = None;
            out.push(DiffLine {
                kind: DiffLineKind::FileHeader,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        let next_is_plus_header = lines
            .get(idx + 1)
            .is_some_and(|next| next.starts_with("+++ "));
        if (line.starts_with("--- ") && (!in_hunk || next_is_plus_header))
            || (line.starts_with("+++ ") && !in_hunk)
        {
            in_hunk = false;
            old_cursor = None;
            new_cursor = None;
            out.push(DiffLine {
                kind: DiffLineKind::FileHeader,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if let Some((old_start, new_start)) = parse_hunk_header(line) {
            in_hunk = true;
            old_cursor = Some(old_start);
            new_cursor = Some(new_start);
            out.push(DiffLine {
                kind: DiffLineKind::Hunk,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if line.starts_with('\\') {
            out.push(DiffLine {
                kind: DiffLineKind::Context,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if line.starts_with('+') {
            let new_num = new_cursor;
            if let Some(n) = new_cursor.as_mut() {
                *n += 1;
            }
            out.push(DiffLine {
                kind: DiffLineKind::Added,
                text: line.to_string(),
                old_line: None,
                new_line: new_num,
            });
            continue;
        }

        if line.starts_with('-') {
            let old_num = old_cursor;
            if let Some(o) = old_cursor.as_mut() {
                *o += 1;
            }
            out.push(DiffLine {
                kind: DiffLineKind::Removed,
                text: line.to_string(),
                old_line: old_num,
                new_line: None,
            });
            continue;
        }

        let old_num = old_cursor;
        let new_num = new_cursor;
        if let Some(o) = old_cursor.as_mut() {
            *o += 1;
        }
        if let Some(n) = new_cursor.as_mut() {
            *n += 1;
        }
        out.push(DiffLine {
            kind: DiffLineKind::Context,
            text: line.to_string(),
            old_line: old_num,
            new_line: new_num,
        });
    }

    out
}

fn is_explicit_file_header(line: &str) -> bool {
    line.starts_with("diff --git ")
        || line.starts_with("index ")
        || line.starts_with("new file mode ")
        || line.starts_with("deleted file mode ")
        || line.starts_with("old mode ")
        || line.starts_with("new mode ")
        || line.starts_with("similarity index ")
        || line.starts_with("dissimilarity index ")
        || line.starts_with("rename from ")
        || line.starts_with("rename to ")
        || line.starts_with("copy from ")
        || line.starts_with("copy to ")
        || line.starts_with("Binary files ")
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;
    Some((old_start, new_start))
}

/// A diff line ready to paint. Ranges are relative to [`DiffRow::code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub line: DiffLine,
    /// Parts that differ from the paired line on the other side.
    pub words: Vec<Range<usize>>,
    pub tokens: LineTokens,
}

impl DiffRow {
    /// The line without its `+`, `-` or space marker.
    pub fn code(&self) -> &str {
        code_of(&self.line)
    }
}

fn code_of(line: &DiffLine) -> &str {
    match line.kind {
        DiffLineKind::Added | DiffLineKind::Removed | DiffLineKind::Context => {
            line.text.strip_prefix(['+', '-', ' ']).unwrap_or(&line.text)
        }
        DiffLineKind::FileHeader | DiffLineKind::Hunk => &line.text,
    }
}

const MAX_WORD_TOKENS: usize = 260;
const MAX_WORD_LINE_LEN: usize = 600;
const MIN_SIMILARITY: f32 = 0.18;

/// Parses a diff and adds syntax colours and word-level changes, cached by its text.
///
/// ```
/// use roger_text::diff::prepare_diff;
/// let rows = prepare_diff("+++ b/a.rs\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n");
/// assert_eq!(&rows[2].code()[rows[2].words[0].clone()], "1");
/// ```
pub fn prepare_diff(unified: &str) -> Arc<Vec<DiffRow>> {
    static CACHE: LazyLock<Mutex<HashMap<String, Arc<Vec<DiffRow>>>>> =
        LazyLock::new(Mutex::default);
    const CACHE_MAX: usize = 64;

    let mut cache = CACHE.lock();
    if let Some(hit) = cache.get(unified) {
        return hit.clone();
    }
    let mut language = None;
    let mut rows: Vec<DiffRow> = parse_unified_diff(unified)
        .into_iter()
        .map(|line| {
            if line.kind == DiffLineKind::FileHeader {
                let path = line
                    .text
                    .strip_prefix("+++ ")
                    .or_else(|| line.text.strip_prefix("--- "))
                    .filter(|p| *p != "/dev/null");
                if let Some(path) = path {
                    language = Language::from_path(path.trim_end_matches(['\t', '"']));
                }
            }
            let highlights = matches!(
                line.kind,
                DiffLineKind::Added | DiffLineKind::Removed | DiffLineKind::Context
            ) && !line.text.starts_with('\\');
            let tokens = language
                .filter(|_| highlights)
                .map(|lang| highlight_line(code_of(&line), lang))
                .unwrap_or_default();
            DiffRow {
                line,
                words: Vec::new(),
                tokens,
            }
        })
        .collect();
    mark_changed_words(&mut rows);
    let rows = Arc::new(rows);
    if cache.len() >= CACHE_MAX {
        cache.clear();
    }
    cache.insert(unified.to_string(), rows.clone());
    rows
}

/// Compares each run of removed lines with the added lines right after it, pair by pair.
fn mark_changed_words(rows: &mut [DiffRow]) {
    let run = |rows: &[DiffRow], from: usize, kind| {
        rows[from..].iter().take_while(|r| r.line.kind == kind).count()
    };
    let mut at = 0;
    while at < rows.len() {
        let removed = run(rows, at, DiffLineKind::Removed);
        if removed == 0 {
            at += 1;
            continue;
        }
        let added = run(rows, at + removed, DiffLineKind::Added);
        for k in 0..removed.min(added) {
            let (old, new) = changed_words(rows[at + k].code(), rows[at + removed + k].code());
            rows[at + k].words = old;
            rows[at + removed + k].words = new;
        }
        at += removed + added;
    }
}

fn word_tokens(text: &str) -> Vec<Range<usize>> {
    let class = |c: char| {
        if c.is_ascii_alphanumeric() || c == '_' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let mut tokens: Vec<Range<usize>> = Vec::new();
    let mut last = 2;
    for (at, c) in text.char_indices() {
        let kind = class(c);
        let end = at + c.len_utf8();
        match tokens.last_mut() {
            Some(token) if kind == last && kind != 2 => token.end = end,
            _ => tokens.push(at..end),
        }
        last = kind;
    }
    tokens
}

type Ranges = Vec<Range<usize>>;

fn changed_words(old: &str, new: &str) -> (Ranges, Ranges) {
    let none = (Vec::new(), Vec::new());
    if old.is_empty()
        || new.is_empty()
        || old == new
        || old.len() > MAX_WORD_LINE_LEN
        || new.len() > MAX_WORD_LINE_LEN
    {
        return none;
    }
    let (a, b) = (word_tokens(old), word_tokens(new));
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    let shorter = a.len().min(b.len());
    let prefix = (0..shorter).take_while(|&i| same(i, i)).count();
    let suffix = (0..shorter - prefix)
        .take_while(|&i| same(a.len() - 1 - i, b.len() - 1 - i))
        .count();
    let (m, n) = (a.len() - prefix - suffix, b.len() - prefix - suffix);
    let whole = |tokens: &[Range<usize>], len: usize| {
        let range = (len > 0).then(|| tokens[prefix].start..tokens[prefix + len - 1].end);
        range.into_iter().collect()
    };
    if m > MAX_WORD_TOKENS || n > MAX_WORD_TOKENS {
        return (whole(&a, m), whole(&b, n));
    }

    let stride = n + 1;
    let mut lcs = vec![0u16; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            lcs[i * stride + j] = if same(prefix + i, prefix + j) {
                lcs[(i + 1) * stride + j + 1] + 1
            } else {
                lcs[(i + 1) * stride + j].max(lcs[i * stride + j + 1])
            };
        }
    }

    let mut common: usize = a[..prefix].iter().chain(&a[prefix + m..]).map(Range::len).sum();
    let mut changed = none.clone();
    let push = |out: &mut Vec<Range<usize>>, token: &Range<usize>| match out.last_mut() {
        Some(last) if last.end == token.start => last.end = token.end,
        _ => out.push(token.clone()),
    };
    let (mut i, mut j) = (0, 0);
    while i < m || j < n {
        if i < m && j < n && same(prefix + i, prefix + j) {
            common += a[prefix + i].len();
            i += 1;
            j += 1;
        } else if j == n || (i < m && lcs[(i + 1) * stride + j] >= lcs[i * stride + j + 1]) {
            push(&mut changed.0, &a[prefix + i]);
            i += 1;
        } else {
            push(&mut changed.1, &b[prefix + j]);
            j += 1;
        }
    }
    let longest = old.trim().len().max(new.trim().len());
    // Marking nearly everything in two unrelated lines is only noise.
    if longest > 0 && (common as f32) < MIN_SIMILARITY * longest as f32 {
        return none;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::TokenKind;

    fn words(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
        let (a, b) = changed_words(old, new);
        (
            a.into_iter().map(|r| old[r].to_string()).collect(),
            b.into_iter().map(|r| new[r].to_string()).collect(),
        )
    }

    #[test]
    fn word_changes_skip_shared_text_and_unrelated_lines() {
        assert_eq!(
            words("let border = 2.0;", "let border = 1.0;"),
            (vec!["2".into()], vec!["1".into()])
        );
        assert_eq!(
            words("call(a, b)", "call(a, extra, b)"),
            (vec![], vec!["extra, ".into()])
        );
        assert_eq!(words("return null;", "import { x } from 'y'"), (vec![], vec![]));
        assert_eq!(words("same", "same"), (vec![], vec![]));
        assert_eq!(words("π = 日本", "π = 日曜"), (vec!["本".into()], vec!["曜".into()]));
    }

    #[test]
    fn rows_pair_runs_and_follow_the_file_language() {
        let rows = prepare_diff(
            "--- a/x.rs\n+++ b/x.rs\n@@ -1,3 +1,3 @@\n fn a() {}\n-let a = 1;\n-let b = 1;\n+let a = 2;\n+let b = 3;\n+let c = 4;\n--- a/n.txt\n+++ b/n.txt\n@@ -1 +1 @@\n-let a = 1;\n",
        );
        let changed: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.words.iter().map(|w| &r.code()[w.clone()]).collect())
            .collect();
        assert_eq!(changed[4..9], [vec!["1"], vec!["1"], vec!["2"], vec!["3"], vec![]]);
        assert_eq!(rows[3].tokens[0].kind, TokenKind::Keyword);
        assert!(rows.last().unwrap().tokens.is_empty());
    }
}
