use super::language::detect_language_from_path;
use super::text::{is_space, trim, utf16_len};
use roger_protocol::GitDiffFile;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const TRUNCATED_DIFF_NOTICE: &str = "Diff truncated (exceeded 200 KB limit)";
const MAX_INLINE_DIFF_TOKENS: usize = 260;
const MAX_INLINE_DIFF_LINE_LEN: usize = 600;
const MIN_COMMON_RATIO: f64 = 0.18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Add,
    Del,
    Meta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
    /// Byte ranges of `text` that differ from the paired line on the other side.
    pub changed: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub section_heading: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDiffFile {
    pub id: String,
    pub old_path: String,
    pub new_path: String,
    pub display_path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
    pub is_new: bool,
    pub is_deleted: bool,
    pub is_renamed: bool,
    pub language: Option<&'static str>,
    pub hunks: Vec<DiffHunk>,
    pub notice: Option<&'static str>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffStatBlock {
    Add,
    Del,
    Neutral,
}

#[derive(Default)]
struct RawFile {
    old_path: String,
    new_path: String,
    status: &'static str,
    is_binary: bool,
    is_new: bool,
    is_deleted: bool,
    is_renamed: bool,
    additions: usize,
    deletions: usize,
    hunks: Vec<DiffHunk>,
}

impl RawFile {
    fn new(old_path: &str, new_path: &str) -> Self {
        Self {
            old_path: old_path.to_string(),
            new_path: new_path.to_string(),
            status: "M",
            ..Self::default()
        }
    }

    fn mark_new(&mut self) {
        self.is_new = true;
        self.status = "A";
    }

    fn mark_deleted(&mut self) {
        self.is_deleted = true;
        self.status = "D";
    }

    fn mark_renamed(&mut self) {
        self.is_renamed = true;
        self.status = "R";
    }
}

fn hash_path_fnv1a(path: &str) -> u32 {
    path.encode_utf16().fold(0x811c_9dc5, |hash, unit| {
        (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    })
}

fn to_base36(mut value: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from_digit(value % 36, 36).unwrap_or('0'));
        value /= 36;
        if value == 0 {
            return out.iter().rev().collect();
        }
    }
}

fn stable_file_id(path: &str, seen: &mut HashMap<String, usize>) -> String {
    let mut slug = String::new();
    let mut in_gap = false;
    for c in path.chars() {
        let keep = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if keep {
            slug.push(c);
        } else if !in_gap {
            slug.push('-');
        }
        in_gap = !keep;
    }
    let trimmed = slug.trim_matches('-');
    let slug = match &trimmed[..trimmed.len().min(64)] {
        "" => "file",
        slug => slug,
    };
    let base = format!("diff-file-{slug}-{}", to_base36(hash_path_fnv1a(path)));
    let count = seen.entry(base.clone()).or_default();
    *count += 1;
    if *count == 1 {
        base
    } else {
        format!("{base}-{count}")
    }
}

// why: git emits a/ b/ by default, and c/ i/ o/ w/ when `diff.mnemonicPrefix` is set.
fn strip_side_prefix(path: &str) -> Option<&str> {
    path.strip_prefix(['a', 'b', 'c', 'i', 'o', 'w'])?
        .strip_prefix('/')
}

fn clean_header_path(path: &str) -> &str {
    let path = trim(path);
    let path = path.strip_prefix('"').unwrap_or(path);
    let path = path.strip_suffix('"').unwrap_or(path);
    strip_side_prefix(path).unwrap_or(path)
}

fn parse_git_header(rest: &str) -> (&str, &str) {
    if let Some(paths) = strip_side_prefix(rest) {
        for (at, _) in paths.match_indices(' ').filter(|(at, _)| *at > 0) {
            if let Some(new_path) = strip_side_prefix(&paths[at + 1..]).filter(|p| !p.is_empty()) {
                return (&paths[..at], new_path);
            }
        }
    }
    (trim(rest), trim(rest))
}

fn take_number(text: &str) -> Option<(u32, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    Some((text[..end].parse().ok()?, &text[end..]))
}

fn take_line_range(text: &str) -> Option<(u32, u32, &str)> {
    let (start, rest) = take_number(text)?;
    match rest.strip_prefix(',') {
        Some(rest) => take_number(rest).map(|(count, rest)| (start, count, rest)),
        None => Some((start, 1, rest)),
    }
}

fn take_spaces(text: &str) -> Option<&str> {
    let rest = text.trim_start_matches(is_space);
    (rest.len() < text.len()).then_some(rest)
}

fn parse_hunk_header(line: &str) -> Option<DiffHunk> {
    let rest = take_spaces(line.strip_prefix("@@")?)?.strip_prefix('-')?;
    let (old_start, old_count, rest) = take_line_range(rest)?;
    let (new_start, new_count, rest) = take_line_range(take_spaces(rest)?.strip_prefix('+')?)?;
    let heading = take_spaces(rest)?.strip_prefix("@@")?;
    Some(DiffHunk {
        header: line.to_string(),
        old_start,
        old_count,
        new_start,
        new_count,
        section_heading: trim(heading).to_string(),
        lines: Vec::new(),
    })
}

fn tokenize(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let mut tokens: Vec<Range<usize>> = Vec::new();
    let mut previous = Class::Other;
    for (at, c) in text.char_indices() {
        let class = if c.is_ascii_alphanumeric() || c == '_' {
            Class::Word
        } else if is_space(c) {
            Class::Space
        } else {
            Class::Other
        };
        let end = at + c.len_utf8();
        match tokens.last_mut() {
            Some(last) if class != Class::Other && class == previous => last.end = end,
            _ => tokens.push(at..end),
        }
        previous = class;
    }
    tokens
}

fn push_merged(ranges: &mut Vec<Range<usize>>, next: &Range<usize>) {
    match ranges.last_mut() {
        Some(last) if next.start <= last.end => last.end = last.end.max(next.end),
        _ => ranges.push(next.clone()),
    }
}

type ChangedRanges = (Vec<Range<usize>>, Vec<Range<usize>>);

/// Word-level changes between two versions of a line, as byte ranges into each side.
pub fn inline_diff_ranges(old: &str, new: &str) -> ChangedRanges {
    if old.is_empty()
        || new.is_empty()
        || old == new
        || utf16_len(old) > MAX_INLINE_DIFF_LINE_LEN
        || utf16_len(new) > MAX_INLINE_DIFF_LINE_LEN
    {
        return ChangedRanges::default();
    }

    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
    let same = |a: &Range<usize>, b: &Range<usize>| old[a.clone()] == new[b.clone()];

    let prefix = old_tokens
        .iter()
        .zip(&new_tokens)
        .take_while(|(a, b)| same(a, b))
        .count();
    let suffix = old_tokens[prefix..]
        .iter()
        .rev()
        .zip(new_tokens[prefix..].iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let old_mid = &old_tokens[prefix..old_tokens.len() - suffix];
    let new_mid = &new_tokens[prefix..new_tokens.len() - suffix];

    if old_mid.len() > MAX_INLINE_DIFF_TOKENS || new_mid.len() > MAX_INLINE_DIFF_TOKENS {
        let span = |tokens: &[Range<usize>]| match (tokens.first(), tokens.last()) {
            (Some(first), Some(last)) => std::iter::once(first.start..last.end).collect(),
            _ => Vec::new(),
        };
        return (span(old_mid), span(new_mid));
    }

    let (m, n) = (old_mid.len(), new_mid.len());
    let stride = n + 1;
    let mut lcs = vec![0u16; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            lcs[i * stride + j] = if same(&old_mid[i], &new_mid[j]) {
                lcs[(i + 1) * stride + j + 1] + 1
            } else {
                lcs[(i + 1) * stride + j].max(lcs[i * stride + j + 1])
            };
        }
    }

    let token_len = |token: &Range<usize>| utf16_len(&old[token.clone()]);
    let mut common: usize = old_tokens[..prefix]
        .iter()
        .chain(&old_tokens[old_tokens.len() - suffix..])
        .map(token_len)
        .sum();
    let mut old_changed = Vec::new();
    let mut new_changed = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < m || j < n {
        if i < m && j < n && same(&old_mid[i], &new_mid[j]) {
            common += token_len(&old_mid[i]);
            i += 1;
            j += 1;
        } else if j == n || (i < m && lcs[(i + 1) * stride + j] >= lcs[i * stride + j + 1]) {
            push_merged(&mut old_changed, &old_mid[i]);
            i += 1;
        } else {
            push_merged(&mut new_changed, &new_mid[j]);
            j += 1;
        }
    }

    // why: marking whole lines that share almost nothing is noise, not a word diff.
    let longest = utf16_len(trim(old)).max(utf16_len(trim(new)));
    if longest > 0 && (common as f64 / longest as f64) < MIN_COMMON_RATIO {
        return ChangedRanges::default();
    }
    (old_changed, new_changed)
}

fn annotate_inline_diffs(lines: &mut [DiffLine]) {
    let run_end = |lines: &[DiffLine], from: usize, kind: DiffLineKind| {
        from + lines[from..].iter().take_while(|l| l.kind == kind).count()
    };
    let mut at = 0;
    while at < lines.len() {
        if lines[at].kind != DiffLineKind::Del {
            at += 1;
            continue;
        }
        let adds = run_end(lines, at, DiffLineKind::Del);
        let end = run_end(lines, adds, DiffLineKind::Add);
        for k in 0..(adds - at).min(end - adds) {
            let (old, new) = inline_diff_ranges(&lines[at + k].text, &lines[adds + k].text);
            lines[at + k].changed = old;
            lines[adds + k].changed = new;
        }
        at = end;
    }
}

#[derive(Default)]
struct DiffReader {
    files: Vec<RawFile>,
    in_hunk: bool,
    old_line: u32,
    new_line: u32,
    /// Index of the file being read when the backend cut the diff short.
    cut_file: Option<usize>,
    saw_truncation: bool,
}

impl DiffReader {
    fn file(&mut self, fallback_path: &str) -> &mut RawFile {
        if self.files.is_empty() {
            self.files.push(RawFile::new(fallback_path, fallback_path));
        }
        let last = self.files.len() - 1;
        &mut self.files[last]
    }

    fn push_line(&mut self, kind: DiffLineKind, text: &str) {
        let mut line = DiffLine {
            kind,
            old_line: None,
            new_line: None,
            text: text.to_string(),
            changed: Vec::new(),
        };
        if matches!(kind, DiffLineKind::Context | DiffLineKind::Del) {
            line.old_line = Some(self.old_line);
            self.old_line += 1;
        }
        if matches!(kind, DiffLineKind::Context | DiffLineKind::Add) {
            line.new_line = Some(self.new_line);
            self.new_line += 1;
        }
        let Some(file) = self.files.last_mut() else {
            return;
        };
        match kind {
            DiffLineKind::Add => file.additions += 1,
            DiffLineKind::Del => file.deletions += 1,
            DiffLineKind::Context | DiffLineKind::Meta => {}
        }
        if let Some(hunk) = file.hunks.last_mut() {
            hunk.lines.push(line);
        }
    }

    fn read_file_header(&mut self, line: &str) -> bool {
        const IGNORED: [&str; 7] = [
            "index ",
            "old mode ",
            "new mode ",
            "similarity index ",
            "dissimilarity index ",
            "copy from ",
            "copy to ",
        ];
        if line.starts_with("... [diff truncated at ") {
            self.saw_truncation = true;
            self.cut_file = self.files.len().checked_sub(1);
        } else if let Some(rest) = line.strip_prefix("diff --git ") {
            let (old_path, new_path) = parse_git_header(rest);
            self.files.push(RawFile::new(old_path, new_path));
            self.in_hunk = false;
        } else if line.starts_with("new file mode ") {
            self.file("diff").mark_new();
        } else if line.starts_with("deleted file mode ") {
            self.file("diff").mark_deleted();
        } else if let Some(path) = line.strip_prefix("rename from ") {
            let file = self.file("diff");
            file.mark_renamed();
            file.old_path = trim(path).to_string();
        } else if let Some(path) = line.strip_prefix("rename to ") {
            let file = self.file("diff");
            file.mark_renamed();
            file.new_path = trim(path).to_string();
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            self.file("diff").is_binary = true;
        } else if IGNORED.iter().any(|prefix| line.starts_with(prefix)) {
        } else if let Some(path) = line.strip_prefix("--- ").filter(|_| !self.in_hunk) {
            match clean_header_path(path) {
                "/dev/null" => self.file("new-file").mark_new(),
                path => self.file(path).old_path = path.to_string(),
            }
        } else if let Some(path) = line.strip_prefix("+++ ").filter(|_| !self.in_hunk) {
            match clean_header_path(path) {
                "/dev/null" => self.file("deleted-file").mark_deleted(),
                path => self.file(path).new_path = path.to_string(),
            }
        } else if let Some(hunk) = parse_hunk_header(line) {
            self.old_line = hunk.old_start;
            self.new_line = hunk.new_start;
            self.file("diff").hunks.push(hunk);
            self.in_hunk = true;
        } else {
            return false;
        }
        true
    }

    fn read(&mut self, raw_diff: &str) {
        let normalized = raw_diff.replace("\r\n", "\n");
        let mut lines = normalized.split('\n').peekable();
        while let Some(line) = lines.next() {
            if self.read_file_header(line) || !self.in_hunk {
                continue;
            }
            if let Some(text) = line.strip_prefix('+') {
                self.push_line(DiffLineKind::Add, text);
            } else if let Some(text) = line.strip_prefix('-') {
                self.push_line(DiffLineKind::Del, text);
            } else if let Some(text) = line.strip_prefix(' ') {
                self.push_line(DiffLineKind::Context, text);
            } else if line.starts_with('\\') {
                self.push_line(DiffLineKind::Meta, line);
            } else if line.is_empty() && lines.peek().is_some() {
                // why: some diff producers drop the leading space on blank context lines.
                self.push_line(DiffLineKind::Context, "");
            }
        }
    }
}

/// Parses a unified diff and merges `git status` metadata, so files the diff text leaves out
/// (untracked or cut off) still get an entry.
pub fn parse_unified_diff(
    raw_diff: &str,
    files_meta: &[GitDiffFile],
    truncated: bool,
) -> Vec<ParsedDiffFile> {
    let mut reader = DiffReader::default();
    reader.read(raw_diff);
    let diff_truncated = truncated || reader.saw_truncation;
    let cut_file = reader.cut_file;

    let meta_by_path: HashMap<&str, &GitDiffFile> =
        files_meta.iter().map(|m| (m.path.as_str(), m)).collect();
    let mut seen_paths = HashSet::new();
    let mut seen_ids = HashMap::new();
    let mut result = Vec::with_capacity(reader.files.len());

    for (index, mut file) in reader.files.into_iter().enumerate() {
        let lookup_path = if file.is_deleted {
            file.old_path.clone()
        } else {
            file.new_path.clone()
        };
        let display_path = if !file.is_deleted && file.is_renamed && file.old_path != file.new_path
        {
            format!("{} → {}", file.old_path, file.new_path)
        } else {
            lookup_path.clone()
        };
        let meta = meta_by_path.get(lookup_path.as_str()).copied();
        let meta_status = meta.map_or("", |m| m.status.as_str());
        for hunk in &mut file.hunks {
            annotate_inline_diffs(&mut hunk.lines);
        }
        let file_truncated = meta.is_some_and(|m| m.truncated) || cut_file == Some(index);
        let or_meta = |own: usize, meta: Option<usize>| match own {
            0 => meta.unwrap_or(0),
            own => own,
        };
        result.push(ParsedDiffFile {
            id: stable_file_id(&lookup_path, &mut seen_ids),
            display_path,
            status: match meta_status {
                "" => file.status.to_string(),
                status => status.to_string(),
            },
            additions: or_meta(file.additions, meta.map(|m| m.additions)),
            deletions: or_meta(file.deletions, meta.map(|m| m.deletions)),
            is_binary: file.is_binary,
            is_new: file.is_new || matches!(meta_status, "A" | "??"),
            is_deleted: file.is_deleted || meta_status == "D",
            is_renamed: file.is_renamed || meta_status == "R",
            language: detect_language_from_path(&lookup_path),
            notice: if file.is_binary {
                Some("Binary file changed")
            } else {
                (file_truncated && file.hunks.is_empty()).then_some(TRUNCATED_DIFF_NOTICE)
            },
            old_path: file.old_path,
            new_path: file.new_path,
            hunks: file.hunks,
            truncated: file_truncated,
        });
        seen_paths.insert(lookup_path);
    }

    for meta in files_meta {
        if seen_paths.contains(&meta.path) {
            continue;
        }
        let untracked = matches!(meta.status.as_str(), "??" | "?");
        let file_truncated = !untracked && (diff_truncated || meta.truncated);
        result.push(ParsedDiffFile {
            id: stable_file_id(&meta.path, &mut seen_ids),
            old_path: meta.path.clone(),
            new_path: meta.path.clone(),
            display_path: meta.path.clone(),
            status: meta.status.clone(),
            additions: meta.additions,
            deletions: meta.deletions,
            is_binary: false,
            is_new: untracked || meta.status == "A",
            is_deleted: meta.status == "D",
            is_renamed: meta.status == "R",
            language: detect_language_from_path(&meta.path),
            hunks: Vec::new(),
            notice: Some(if untracked {
                "Untracked file (not yet staged)"
            } else if file_truncated {
                TRUNCATED_DIFF_NOTICE
            } else {
                "No text diff available"
            }),
            truncated: file_truncated,
        });
    }
    result
}

pub fn is_unified_diff(text: &str) -> bool {
    fn is_strict_hunk_header(line: &str) -> bool {
        let Some((_, _, rest)) = line.strip_prefix("@@ -").and_then(take_line_range) else {
            return false;
        };
        rest.strip_prefix(" +")
            .and_then(take_line_range)
            .is_some_and(|(_, _, rest)| rest.starts_with(" @@"))
    }
    text.split(['\n', '\r'])
        .any(|line| line.starts_with("diff --git ") || is_strict_hunk_header(line))
}

/// GitHub-style diffstat bar: added, then deleted, then neutral blocks.
pub fn diff_stat_blocks(additions: usize, deletions: usize, total: usize) -> Vec<DiffStatBlock> {
    let changed = additions + deletions;
    if changed == 0 {
        return vec![DiffStatBlock::Neutral; total];
    }
    let share = |count: usize| {
        let blocks = (count as f64 / changed as f64 * total as f64).round() as usize;
        blocks.max(usize::from(count > 0))
    };
    let (mut add, mut del) = (share(additions), share(deletions));
    while add + del > total {
        if add >= del && add > 1 {
            add -= 1;
        } else if del > 1 {
            del -= 1;
        } else {
            break;
        }
    }
    let mut blocks = vec![DiffStatBlock::Add; add];
    blocks.resize(add + del, DiffStatBlock::Del);
    blocks.resize(total.max(add + del), DiffStatBlock::Neutral);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(path: &str, status: &str, additions: usize, deletions: usize) -> GitDiffFile {
        GitDiffFile {
            path: path.into(),
            status: status.into(),
            additions,
            deletions,
            truncated: false,
        }
    }

    fn one_line_diff(path: &str, old: &str, new: &str) -> String {
        format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-{old}\n+{new}\n")
    }

    #[test]
    fn strips_git_mnemonic_prefixes() {
        let raw = [
            "diff --git c/src/a.ts w/src/a.ts",
            "index 1111111..2222222 100644",
            "--- c/src/a.ts",
            "+++ w/src/a.ts",
            "@@ -1,1 +1,2 @@",
            " const a = 1;",
            "+const b = 2;",
            "",
        ]
        .join("\n");
        let files = parse_unified_diff(&raw, &[meta("src/a.ts", "M", 1, 0)], false);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].new_path, "src/a.ts");
        assert_eq!(files[0].old_path, "src/a.ts");
        assert_eq!(files[0].hunks.len(), 1);
    }

    #[test]
    fn still_strips_default_prefixes() {
        let files = parse_unified_diff(&one_line_diff("x.ts", "x", "y"), &[], false);
        assert_eq!(files[0].new_path, "x.ts");
        assert_eq!((files[0].additions, files[0].deletions), (1, 1));
    }

    #[test]
    fn ids_are_stable_by_path_and_disambiguate_duplicates() {
        let diff_a = one_line_diff("src/a.ts", "a", "b");
        let diff_b = one_line_diff("src/b.ts", "1", "2");
        let only_b = parse_unified_diff(&diff_b, &[], false);
        let both = parse_unified_diff(&format!("{diff_a}\n{diff_b}"), &[], false);
        assert_eq!(both[1].id, only_b[0].id);
        assert_ne!(both[0].id, both[1].id);

        let slugs = format!(
            "{}{}",
            one_line_diff("foo/bar.ts", "a", "b"),
            one_line_diff("foo-bar.ts", "c", "d")
        );
        let same_slug = parse_unified_diff(&slugs, &[], false);
        assert_ne!(same_slug[0].id, same_slug[1].id);

        let dup = parse_unified_diff(&format!("{diff_a}\n{diff_a}"), &[], false);
        assert_eq!(dup[1].id, format!("{}-2", dup[0].id));
    }

    #[test]
    fn marks_missing_files_in_truncated_diffs() {
        let raw = format!(
            "{}... [diff truncated at 200 KB]",
            one_line_diff("src/first.ts", "old", "new")
        );
        let parsed = parse_unified_diff(
            &raw,
            &[
                meta("src/first.ts", "M", 1, 1),
                meta("src/omitted.ts", "M", 42, 3),
                meta("src/new-untracked.ts", "??", 10, 0),
            ],
            false,
        );
        let find = |path: &str| parsed.iter().find(|f| f.new_path == path).unwrap();
        assert!(find("src/omitted.ts").truncated);
        assert_eq!(find("src/omitted.ts").notice, Some(TRUNCATED_DIFF_NOTICE));
        assert!(!find("src/new-untracked.ts").truncated);
        assert_eq!(
            find("src/new-untracked.ts").notice,
            Some("Untracked file (not yet staged)")
        );

        let via_option = parse_unified_diff("", &[meta("src/big.ts", "M", 500, 0)], true);
        assert!(via_option[0].truncated);
        assert_eq!(via_option[0].notice, Some(TRUNCATED_DIFF_NOTICE));

        let big = GitDiffFile {
            truncated: true,
            ..meta("src/meta-big.ts", "M", 500, 0)
        };
        let via_meta = parse_unified_diff("", &[big], false);
        assert!(via_meta[0].truncated);
        assert_eq!(via_meta[0].notice, Some(TRUNCATED_DIFF_NOTICE));

        let whole = parse_unified_diff("", &[meta("src/empty.ts", "M", 0, 0)], false);
        assert!(!whole[0].truncated);
        assert_eq!(whole[0].notice, Some("No text diff available"));
    }

    #[test]
    fn word_ranges_slice_multibyte_text_safely() {
        let old = "let naïve = \"café ☕\";";
        let new = "let naïve = \"thé ☕\";";
        let (old_ranges, new_ranges) = inline_diff_ranges(old, new);
        assert_eq!(old_ranges.len(), 1);
        assert_eq!(&old[old_ranges[0].clone()], "caf");
        assert_eq!(&new[new_ranges[0].clone()], "th");
        assert_eq!(
            inline_diff_ranges("alpha beta", "(){}[];,.<>"),
            Default::default()
        );
    }

    #[test]
    fn detects_unified_diffs_only_at_line_starts() {
        assert!(is_unified_diff("note\n@@ -1,2 +3 @@ fn"));
        assert!(is_unified_diff("diff --git a/x b/x"));
        assert!(!is_unified_diff("see @@ -1 +1 @@"));
        assert!(!is_unified_diff(""));
    }

    #[test]
    fn stat_blocks_always_show_each_side_that_changed() {
        use DiffStatBlock::{Add, Del, Neutral};
        assert_eq!(diff_stat_blocks(0, 0, 5), [Neutral; 5]);
        assert_eq!(diff_stat_blocks(1000, 1, 5), [Add, Add, Add, Add, Del]);
        assert_eq!(diff_stat_blocks(1, 1, 5), [Add, Add, Del, Del, Del]);
        assert_eq!(diff_stat_blocks(3, 0, 5), [Add; 5]);
    }
}
