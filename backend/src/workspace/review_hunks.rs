//! Splits a diff into hunks and rates each one with fixed safety rules and the repo's review guide.

use crate::models::{HunkReview, HunkVerdict, ReviewHunk, ReviewLevel, ReviewStory};
use crate::workspace::change_guide::{
    detect_removed_guard_hunk, detect_schema_ddl_hunk, detect_security_hunk, extract_path_from_diff_header,
    has_secret_literal, is_agent_instruction_doc, is_assertion_line, is_generated_or_vendored, is_lockfile,
    is_plain_doc, is_security_path, is_static_asset, is_svg_path, is_test_path, is_ui_component_path,
    is_ui_style_path, path_basename, strip_git_header_path, FileHunkInfo,
};
use crate::workspace::git_diff::{ScopedDiffFile, ScopedGitDiff};
use ring::digest;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

pub const REVIEW_GUIDE_PATH: &str = ".agents/roger/review-guide.md";

const SPLIT_ABOVE_CHANGED_LINES: usize = 80;
const SPLIT_MIN_CHANGED_LINES: usize = 30;
const SPLIT_MAX_CHANGED_LINES: usize = 100;
const MAX_PATCH_LINES: usize = 400;
const MAX_TOTAL_PATCH_BYTES: usize = 600_000;
const GIT_TIMEOUT_SECS: u64 = 6;

// ============================================================================
// Repo review guide
// ============================================================================

#[derive(Debug, Clone)]
pub struct GuideArea {
    pub name: String,
    pub level: ReviewLevel,
    pub globs: Vec<String>,
    pub why: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoGuide {
    pub areas: Vec<GuideArea>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

enum GuideSection {
    Preamble,
    Level(ReviewLevel),
    Notes,
    Unknown,
}

pub fn parse_review_guide(markdown: &str) -> RepoGuide {
    let mut guide = RepoGuide::default();
    let mut section = GuideSection::Preamble;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            section = match heading.trim().to_ascii_lowercase().as_str() {
                "critical" => GuideSection::Level(ReviewLevel::Critical),
                "high" => GuideSection::Level(ReviewLevel::High),
                "medium" => GuideSection::Level(ReviewLevel::Medium),
                "low" => GuideSection::Level(ReviewLevel::Low),
                "notes" => GuideSection::Notes,
                _ => {
                    guide.warnings.push(format!("Heading \"{}\" isn't recognised", heading.trim()));
                    GuideSection::Unknown
                }
            };
            continue;
        }
        let Some(bullet) = trimmed.strip_prefix("- ") else {
            continue;
        };
        match section {
            GuideSection::Notes => guide.notes.push(bullet.to_string()),
            GuideSection::Level(level) => match parse_area(bullet, level) {
                Some(area) => guide.areas.push(area),
                None => guide.warnings.push(format!(
                    "\"{}\" names no folders",
                    bullet.chars().take(60).collect::<String>()
                )),
            },
            GuideSection::Preamble | GuideSection::Unknown => {}
        }
    }
    guide
}

fn parse_area(bullet: &str, level: ReviewLevel) -> Option<GuideArea> {
    let (name, rest) = bullet.strip_prefix("**")?.split_once("**")?;
    let pieces: Vec<&str> = rest.split('`').collect();
    let globs: Vec<String> = pieces
        .iter()
        .skip(1)
        .step_by(2)
        .map(|g| g.trim().trim_start_matches("./").to_string())
        .filter(|g| g.contains(['/', '.', '*']))
        .collect();
    if globs.is_empty() {
        return None;
    }
    let why = pieces.last().copied().unwrap_or_default().trim_matches([' ', '.', ':', ',']);
    Some(GuideArea {
        name: name.trim().to_string(),
        level,
        globs,
        why: why.to_string(),
    })
}

/// Path glob where `*` stays inside one segment, `**` crosses segments and a bare folder matches its contents.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    if !pattern.contains('*') {
        let folder = pattern.trim_end_matches('/');
        return path == folder || path.starts_with(&format!("{folder}/"));
    }
    let pat: Vec<&str> = pattern.split('/').collect();
    let segs: Vec<&str> = path.split('/').collect();
    match_segments(&pat, &segs)
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| match_segments(rest, &path[skip..])),
        Some((head, rest)) => path
            .split_first()
            .is_some_and(|(seg, tail)| match_segment(head, seg) && match_segments(rest, tail)),
    }
}

fn match_segment(pattern: &str, segment: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == segment;
    };
    let Some(remaining) = segment.strip_prefix(prefix) else {
        return false;
    };
    (0..=remaining.len())
        .filter(|i| remaining.is_char_boundary(*i))
        .any(|i| match_segment(rest, &remaining[i..]))
}

impl RepoGuide {
    /// The most specific glob wins, so a named folder can sit above or below a catch-all around it;
    /// equally specific matches take the higher level.
    fn area_for(&self, path: &str) -> Option<&GuideArea> {
        self.areas
            .iter()
            .flat_map(|area| {
                area.globs
                    .iter()
                    .filter(|g| glob_matches(g, path))
                    .map(move |g| (g.chars().filter(|c| *c != '*').count(), area.level, area))
            })
            .max_by_key(|(specificity, level, _)| (*specificity, *level))
            .map(|(_, _, area)| area)
    }
}

async fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(GIT_TIMEOUT_SECS), cmd.output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// Reads the guide from the base branch, never the working tree, so a change can't relax its own review.
pub async fn read_repo_guide(workspace: &Path, base_ref: Option<&str>) -> Option<RepoGuide> {
    let refs: Vec<&str> = match base_ref {
        Some(base) => vec![base],
        None => vec!["main", "master", "origin/main", "origin/master", "HEAD"],
    };
    for reference in refs {
        let exists = git_output(workspace, &["rev-parse", "--verify", "--quiet", &format!("{reference}^{{commit}}")])
            .await
            .is_some();
        if !exists {
            continue;
        }
        let raw = git_output(workspace, &["show", &format!("{reference}:{REVIEW_GUIDE_PATH}")]).await?;
        let mut guide = parse_review_guide(&raw);
        if let Some(listing) = git_output(workspace, &["ls-tree", "-r", "--full-tree", "--name-only", reference]).await {
            let files: Vec<&str> = listing.lines().collect();
            for glob in guide.areas.iter().flat_map(|a| &a.globs) {
                if !files.iter().any(|f| glob_matches(glob, f)) {
                    guide.warnings.push(format!("`{glob}` matches no files"));
                }
            }
        }
        return Some(guide);
    }
    None
}

// ============================================================================
// Hunk extraction and splitting
// ============================================================================

#[derive(Debug, Clone, Default)]
struct RawHunk {
    old_start: usize,
    new_start: usize,
    section: String,
    lines: Vec<String>,
}

impl RawHunk {
    fn added(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|l| l.strip_prefix('+'))
    }

    fn deleted(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|l| l.strip_prefix('-'))
    }

    fn info(&self) -> FileHunkInfo {
        FileHunkInfo {
            raw_hunk: String::new(),
            added_lines: self.added().map(str::to_string).collect(),
            deleted_lines: self.deleted().map(str::to_string).collect(),
        }
    }

    fn patch(&self) -> String {
        let old_count = self.lines.iter().filter(|l| l.starts_with([' ', '-'])).count();
        let new_count = self.lines.iter().filter(|l| l.starts_with([' ', '+'])).count();
        let section = if self.section.is_empty() {
            String::new()
        } else {
            format!(" {}", self.section)
        };
        let shown = self.lines.len().min(MAX_PATCH_LINES);
        let mut out = format!(
            "@@ -{},{old_count} +{},{new_count} @@{section}\n",
            self.old_start, self.new_start
        );
        for line in &self.lines[..shown] {
            out.push_str(line);
            out.push('\n');
        }
        if shown < self.lines.len() {
            out.push_str(&format!("\\ {} more lines not shown; open the full diff\n", self.lines.len() - shown));
        }
        out
    }
}

fn parse_range_start(token: &str) -> usize {
    token
        .trim_start_matches(['-', '+'])
        .split(',')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn parse_hunk_header(line: &str) -> RawHunk {
    let mut parts = line.splitn(3, "@@");
    parts.next();
    let ranges = parts.next().unwrap_or_default();
    let section = parts.next().unwrap_or_default().trim().to_string();
    let mut tokens = ranges.split_whitespace();
    RawHunk {
        old_start: tokens.next().map(parse_range_start).unwrap_or(0),
        new_start: tokens.next().map(parse_range_start).unwrap_or(0),
        section,
        lines: Vec::new(),
    }
}

fn parse_hunks(raw_diff: &str) -> HashMap<String, Vec<RawHunk>> {
    let mut files: HashMap<String, Vec<RawHunk>> = HashMap::new();
    let mut path: Option<String> = None;
    let mut hunks: Vec<RawHunk> = Vec::new();
    let flush = |files: &mut HashMap<String, Vec<RawHunk>>, path: &mut Option<String>, hunks: &mut Vec<RawHunk>| {
        if let Some(p) = path.take() {
            files.entry(p).or_default().append(hunks);
        }
        hunks.clear();
    };
    for line in raw_diff.lines() {
        if line.starts_with("diff --git ") {
            flush(&mut files, &mut path, &mut hunks);
            path = extract_path_from_diff_header(line);
        } else if line.starts_with("@@ ") {
            hunks.push(parse_hunk_header(line));
        } else if let Some(current) = hunks.last_mut() {
            if line.starts_with([' ', '+', '-']) {
                current.lines.push(line.to_string());
            }
        } else if let Some(renamed) = strip_git_header_path(line, "+++ ") {
            path = Some(renamed);
        }
    }
    flush(&mut files, &mut path, &mut hunks);
    files
}

fn indent_of(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

fn starts_section(previous: &str, line: &str) -> bool {
    let body = &line[1..];
    let prior = &previous[1..];
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return false;
    }
    const DECLARATIONS: [&str; 16] = [
        "fn ", "pub ", "async ", "function ", "export ", "class ", "impl ", "struct ", "enum ", "interface ",
        "describe(", "test(", "def ", "## ", "<script", "<style",
    ];
    if indent_of(body) <= 2 && DECLARATIONS.iter().any(|d| trimmed.starts_with(d)) {
        return true;
    }
    indent_of(body) == 0 && (prior.trim().is_empty() || trimmed.ends_with('{'))
}

/// Cuts a very large hunk at declaration boundaries, never between a removed block and its replacement.
fn split_hunk(hunk: RawHunk) -> Vec<RawHunk> {
    let changed = hunk.lines.iter().filter(|l| !l.starts_with(' ')).count();
    if changed <= SPLIT_ABOVE_CHANGED_LINES {
        return vec![hunk];
    }
    let mut pieces: Vec<RawHunk> = Vec::new();
    let mut current = RawHunk {
        old_start: hunk.old_start,
        new_start: hunk.new_start,
        section: hunk.section.clone(),
        lines: Vec::new(),
    };
    let (mut old_line, mut new_line) = (hunk.old_start, hunk.new_start);
    let mut size = 0;
    for line in &hunk.lines {
        if let Some(previous) = current.lines.last() {
            let same_block = !previous.starts_with('-') && !line.starts_with('-');
            let due = (size >= SPLIT_MIN_CHANGED_LINES && starts_section(previous, line))
                || size >= SPLIT_MAX_CHANGED_LINES;
            if same_block && due {
                let section = line[1..].trim().chars().take(80).collect();
                pieces.push(std::mem::replace(
                    &mut current,
                    RawHunk { old_start: old_line, new_start: new_line, section, lines: Vec::new() },
                ));
                size = 0;
            }
        }
        if !line.starts_with('+') {
            old_line += 1;
        }
        if !line.starts_with('-') {
            new_line += 1;
        }
        if !line.starts_with(' ') {
            size += 1;
        }
        current.lines.push(line.clone());
    }
    pieces.push(current);
    pieces
}

// ============================================================================
// Mechanical changes: formatting, comments and imports
// ============================================================================

/// Drops whitespace that cannot change meaning: outside quotes, and not the only thing separating two words.
fn squash<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let joined = lines.collect::<Vec<_>>().join("\n");
    let mut out = String::with_capacity(joined.len());
    let mut quote: Option<char> = None;
    let mut pending_space = false;
    let mut escaped = false;
    for c in joined.chars() {
        if quote.is_none() && c.is_whitespace() {
            pending_space = true;
            continue;
        }
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if pending_space && is_word(c) && out.chars().next_back().is_some_and(is_word) {
            out.push(' ');
        }
        pending_space = false;
        match quote {
            Some(q) if c == q && !escaped => quote = None,
            None if matches!(c, '"' | '\'' | '`') => quote = Some(c),
            // An unterminated quote (an apostrophe in prose) must not swallow the rest of the hunk.
            Some(q) if c == '\n' && q != '`' => quote = None,
            _ => {}
        }
        escaped = c == '\\' && !escaped;
        out.push(c);
    }
    out
}

fn extension(path: &str) -> &str {
    path_basename(path).rsplit_once('.').map(|(_, ext)| ext).unwrap_or_default()
}

fn is_indentation_significant(path: &str) -> bool {
    matches!(extension(path), "py" | "yaml" | "yml" | "coffee" | "haml" | "pug" | "mk")
        || path_basename(path).eq_ignore_ascii_case("makefile")
}

const COMMENT_DIRECTIVES: [&str; 7] =
    ["eslint-", "@ts-", "noqa", "type: ignore", "go:build", "svelte-ignore", "nosemgrep"];

fn is_comment_text(path: &str, trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    if COMMENT_DIRECTIVES.iter().any(|d| trimmed.contains(d)) {
        return false;
    }
    let ext = extension(path);
    let whole_block = |open: &str, close: &str| {
        trimmed.starts_with(open) && trimmed.find(close).is_none_or(|i| i + close.len() == trimmed.len())
    };
    match ext {
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "svelte" | "vue" | "go" | "java" | "c" | "h" | "cpp"
        | "swift" | "kt" | "css" | "scss" | "prisma" => {
            trimmed.starts_with("//")
                || whole_block("/*", "*/")
                || trimmed == "*"
                || trimmed == "*/"
                || (trimmed.starts_with("* ") && !trimmed.ends_with(';'))
                || (matches!(ext, "svelte" | "vue") && whole_block("<!--", "-->"))
        }
        "py" | "sh" | "rb" | "yaml" | "yml" | "toml" => trimmed.starts_with('#') && !trimmed.starts_with("#!"),
        "sql" => trimmed.starts_with("--"),
        "html" | "xml" => whole_block("<!--", "-->"),
        _ => false,
    }
}

/// A new or removed `/*` can switch unchanged code off or on without that code appearing as changed.
fn comments_swallow_code(path: &str, hunk: &RawHunk, sign: char) -> bool {
    let mut open_from_change = false;
    for line in hunk.lines.iter().filter(|l| l.starts_with([' ', sign])) {
        let trimmed = line[1..].trim();
        if open_from_change && line.starts_with(' ') && !is_comment_text(path, trimmed) {
            return true;
        }
        match (trimmed.rfind("/*"), trimmed.rfind("*/")) {
            (Some(open), close) if close.is_none_or(|c| c < open) => open_from_change = line.starts_with(sign),
            (_, Some(_)) => open_from_change = false,
            _ => {}
        }
    }
    open_from_change
}

fn import_lines(lines: &[&str]) -> Vec<bool> {
    let opens = |t: &str| {
        (t.starts_with("import ") && !t.starts_with("import("))
            || t.starts_with("use ")
            || t.starts_with("pub use ")
            || (t.starts_with("export ") && t.contains(" from "))
            || t.starts_with("export * ")
            || (t.starts_with("from ") && t.contains(" import "))
            || ((t.starts_with("mod ") || t.starts_with("pub mod ")) && t.ends_with(';'))
    };
    let is_member = |t: &str| {
        t.is_empty()
            || t.trim_end_matches(',')
                .split_whitespace()
                .all(|w| w == "as" || w == "type" || w.chars().all(|c| c.is_alphanumeric() || "_:{}*".contains(c)))
                && !t.contains(['(', '='])
                && (t.ends_with(',') || !t.contains(' ') || t.contains(" as "))
    };
    let mut flags = vec![false; lines.len()];
    let mut inside = false;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if inside {
            flags[i] = true;
            inside = !(t.starts_with('}') || t.ends_with(';'));
        } else if opens(t) {
            flags[i] = true;
            inside = t.ends_with('{') || (t.ends_with(',') && t.contains('{'));
        }
    }
    // A hunk can start inside an import block, so also walk back from its closing line.
    for (i, line) in lines.iter().enumerate() {
        if line.trim().starts_with("} from ") {
            flags[i] = true;
            for j in (0..i).rev() {
                if !is_member(lines[j].trim()) {
                    break;
                }
                flags[j] = true;
            }
        }
    }
    flags
}

fn imports_only(hunk: &RawHunk) -> bool {
    ['+', '-'].into_iter().all(|sign| {
        let side: Vec<&String> = hunk.lines.iter().filter(|l| l.starts_with([' ', sign])).collect();
        let bodies: Vec<&str> = side.iter().map(|l| &l[1..]).collect();
        let flags = import_lines(&bodies);
        side.iter()
            .zip(flags)
            .all(|(line, is_import)| line.starts_with(' ') || is_import || line[1..].trim().is_empty())
    })
}

fn mechanical_reason(path: &str, hunk: &RawHunk) -> Option<&'static str> {
    if !is_indentation_significant(path) && squash(hunk.added()) == squash(hunk.deleted()) {
        return Some("Formatting only");
    }
    let comments_only = hunk.added().chain(hunk.deleted()).all(|l| is_comment_text(path, l.trim()));
    if comments_only && !comments_swallow_code(path, hunk, '+') && !comments_swallow_code(path, hunk, '-') {
        return Some("Comments only");
    }
    imports_only(hunk).then_some("Imports only")
}

// ============================================================================
// Rating
// ============================================================================

struct Rating {
    level: ReviewLevel,
    verdict: HunkVerdict,
    area: String,
    reason: Option<String>,
    rule: Option<String>,
}

impl Rating {
    fn always(area: &str, level: ReviewLevel, rule: &str) -> Self {
        Self {
            level,
            verdict: HunkVerdict::Review,
            area: area.to_string(),
            reason: None,
            rule: Some(rule.to_string()),
        }
    }

    fn by_level(area: &str, level: ReviewLevel) -> Self {
        let verdict = match level {
            ReviewLevel::Critical | ReviewLevel::High => HunkVerdict::Review,
            ReviewLevel::Medium => HunkVerdict::Unranked,
            ReviewLevel::Low => HunkVerdict::Skim,
        };
        Self { level, verdict, area: area.to_string(), reason: None, rule: None }
    }

    fn mechanical(area: &str, reason: &str) -> Self {
        Self {
            level: ReviewLevel::Low,
            verdict: HunkVerdict::Mechanical,
            area: area.to_string(),
            reason: Some(reason.to_string()),
            rule: None,
        }
    }
}

struct FileContext<'a> {
    file: &'a ScopedDiffFile,
    added: Vec<String>,
    net_assertions_removed: bool,
}

const STRONG_SECRET_MARKERS: [&str; 5] = ["-----BEGIN ", "ghp_", "sk_live_", "sk-proj-", "AKIA"];

fn adds_secret(path: &str, hunk: &RawHunk, is_test: bool) -> bool {
    hunk.added().any(|line| {
        // A secret is leaked whether or not it sits in a comment.
        let code = line.trim().trim_start_matches(['/', '#', '*', ' ']);
        has_secret_literal(code)
            && (!(is_test || is_plain_doc(path)) || STRONG_SECRET_MARKERS.iter().any(|m| code.contains(m)))
    })
}

fn removes_coverage(ctx: &FileContext, hunk: &RawHunk, is_test: bool) -> bool {
    const SKIPS: [&str; 8] =
        [".skip(", "it.only", "test.only", "xit(", "xdescribe(", "#[ignore", "@pytest.mark.skip", "t.Skip("];
    if is_test && hunk.added().any(|l| SKIPS.iter().any(|s| l.contains(s))) {
        return true;
    }
    let count = |lines: &mut dyn Iterator<Item = &str>| lines.filter(|l| is_assertion_line(l.trim())).count();
    ctx.net_assertions_removed && count(&mut hunk.deleted()) > count(&mut hunk.added())
}

fn touches_route(hunk: &RawHunk) -> bool {
    const ROUTES: [&str; 12] = [
        ".route(\"", ".route('", "app.get(", "app.post(", "app.put(", "app.patch(", "app.delete(", "router.get(",
        "router.post(", "router.put(", "router.patch(", "router.delete(",
    ];
    hunk.added().chain(hunk.deleted()).any(|l| ROUTES.iter().any(|r| l.contains(r)))
}

fn has_path_word(path: &str, words: &[&str]) -> bool {
    path.to_ascii_lowercase()
        .split(['/', '.', '-', '_'])
        .any(|segment| words.contains(&segment))
}

/// Rules no repo guide can turn off: secrets, security, stored data, removed checks and weakened tests.
fn floor_rating(ctx: &FileContext, hunk: &RawHunk, mechanical: Option<&'static str>) -> Option<Rating> {
    let path = ctx.file.path.as_str();
    let is_test = is_test_path(path);
    let is_doc = is_plain_doc(path);
    if adds_secret(path, hunk, is_test) {
        return Some(Rating::always("Security and access", ReviewLevel::Critical, "a possible secret was added"));
    }
    if path == REVIEW_GUIDE_PATH {
        return Some(Rating::always("Review rules", ReviewLevel::Critical, "it changes how reviews are ranked"));
    }
    if mechanical.is_some() {
        return None;
    }
    let mut info = hunk.info();
    // Every Svelte and Vue component opens with its own script block, which is not injected markup.
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".svelte") || lower.ends_with(".vue") {
        info.added_lines.retain(|line| !line.starts_with("<script"));
    }
    let is_markup = is_svg_path(path) || is_ui_component_path(path);
    if !is_test && !is_doc && detect_security_hunk(&info, is_markup).is_some() {
        return Some(Rating::always(
            "Security and access",
            ReviewLevel::Critical,
            "it runs commands, markup or queries built from text",
        ));
    }
    let security_file = !is_test && !is_doc && !is_ui_style_path(path) && is_security_path(path);
    let agent_permissions = is_agent_instruction_doc(path)
        && hunk.added().any(|l| {
            let lower = l.to_ascii_lowercase();
            ["permission", "bypass", "sudo", "secret"].iter().any(|w| lower.contains(w))
        });
    if security_file || agent_permissions {
        return Some(Rating::always("Security and access", ReviewLevel::Critical, "it touches security or access"));
    }
    let lower = path.to_ascii_lowercase();
    let schema_file = !is_test
        && !is_doc
        && (has_path_word(&lower, &["migrations", "migration"])
            || lower.ends_with(".sql")
            || lower.ends_with(".prisma")
            || path_basename(&lower).starts_with("schema."));
    if schema_file || (!is_test && !is_doc && detect_schema_ddl_hunk(&info).is_some()) {
        return Some(Rating::always(
            "Schema and stored data",
            ReviewLevel::Critical,
            "it changes stored data or its shape",
        ));
    }
    let guard = FileHunkInfo { added_lines: ctx.added.clone(), ..hunk.info() };
    if !is_test && !is_doc && detect_removed_guard_hunk(&guard) {
        return Some(Rating::always("Removed checks", ReviewLevel::High, "a check or error path was removed"));
    }
    if !is_doc && removes_coverage(ctx, hunk, is_test) {
        return Some(Rating::always("Tests", ReviewLevel::High, "a test was weakened"));
    }
    None
}

/// Built-in ratings a repo guide is allowed to move up or down.
fn default_rating(ctx: &FileContext, hunk: &RawHunk) -> Rating {
    let path = ctx.file.path.as_str();
    let lower = path.to_ascii_lowercase();
    let base = path_basename(&lower);
    if is_test_path(path) {
        return Rating::by_level("Tests", ReviewLevel::Low);
    }
    if has_path_word(path, &["terms", "privacy", "legal", "consent", "gdpr"]) {
        return Rating::always("Legal and consent", ReviewLevel::Critical, "it changes legal or consent wording");
    }
    if is_plain_doc(path) || is_agent_instruction_doc(path) {
        return Rating::by_level("Docs", ReviewLevel::Low);
    }
    let route_file = (lower.contains("app/api/") && base.starts_with("route."))
        || base.contains("webhook")
        || base.starts_with("openapi")
        || lower.ends_with(".proto")
        || lower.ends_with(".graphql");
    if route_file || touches_route(hunk) {
        return Rating::always("External boundaries", ReviewLevel::Critical, "it changes an API route or contract");
    }
    let deploys = lower.contains(".github/workflows/")
        || lower.ends_with(".tf")
        || has_path_word(path, &["terraform", "k8s", "helm", "infrastructure"])
        || base.starts_with("dockerfile")
        || base.starts_with("docker-compose")
        || base.starts_with("electron-builder")
        || matches!(base, "vercel.json" | "fly.toml" | "netlify.toml" | "procfile");
    if deploys {
        return Rating::by_level("Deploys and infrastructure", ReviewLevel::High);
    }
    if matches!(base, "package.json" | "cargo.toml" | "go.mod" | "pyproject.toml") {
        return Rating::by_level("Dependencies", ReviewLevel::High);
    }
    if has_path_word(path, &["devtools"]) {
        return Rating::by_level("Internal tools", ReviewLevel::Low);
    }
    if is_ui_component_path(path) || is_ui_style_path(path) || is_static_asset(path) || is_svg_path(path) {
        return Rating::by_level("UI", ReviewLevel::Low);
    }
    let shared_shape = matches!(base, "types.ts" | "models.rs" | "api.ts" | "api.rs" | "routes.rs");
    let removes_public = hunk.deleted().any(|l| {
        let t = l.trim();
        (t.starts_with("pub ") || t.starts_with("export ")) && !ctx.added.iter().any(|a| a.trim() == t)
    });
    if shared_shape && removes_public {
        return Rating::by_level("External boundaries", ReviewLevel::High);
    }
    Rating::by_level("Internal logic", ReviewLevel::Medium)
}

fn rate(ctx: &FileContext, hunk: &RawHunk, guide: Option<&RepoGuide>) -> Rating {
    let path = ctx.file.path.as_str();
    let mechanical = mechanical_reason(path, hunk);
    if let Some(rating) = floor_rating(ctx, hunk, mechanical) {
        return rating;
    }
    if let Some(reason) = mechanical {
        return Rating::mechanical("Mechanical", reason);
    }
    let fallback = default_rating(ctx, hunk);
    let Some(area) = guide.and_then(|g| g.area_for(path)) else {
        return fallback;
    };
    // A folder the guide names does not turn its tests or notes into code worth reading.
    if is_test_path(path) || (is_plain_doc(path) && fallback.rule.is_none()) {
        return fallback;
    }
    if area.level == ReviewLevel::Critical {
        let rule = format!("your review guide marks {} as critical", area.name);
        return Rating::always(&area.name, ReviewLevel::Critical, &rule);
    }
    Rating::by_level(&area.name, area.level)
}

fn whole_file_mechanical(file: &ScopedDiffFile) -> Option<&'static str> {
    if is_lockfile(&file.path) {
        Some("Lockfile")
    } else if is_generated_or_vendored(&file.path) {
        Some("Generated file")
    } else if file.is_rename_only {
        Some("Renamed without changes")
    } else if file.is_whitespace_only {
        Some("Formatting only")
    } else {
        None
    }
}

// ============================================================================
// Building the review
// ============================================================================

fn short_hash(path: &str, body: &str) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(path.as_bytes());
    ctx.update(b"\0");
    ctx.update(body.as_bytes());
    ctx.finish().as_ref()[..6].iter().map(|b| format!("{b:02x}")).collect()
}

fn next_key(seen: &mut HashMap<String, usize>, path: &str, body: &str) -> String {
    let hash = short_hash(path, body);
    let occurrence = seen.entry(hash.clone()).or_default();
    *occurrence += 1;
    format!("hunk:{hash}-{occurrence}")
}

fn build_hunk(key: String, file: &ScopedDiffFile, raw: Option<&RawHunk>, rating: Rating) -> ReviewHunk {
    ReviewHunk {
        key,
        path: file.path.clone(),
        old_start: raw.map_or(0, |h| h.old_start),
        new_start: raw.map_or(0, |h| h.new_start),
        additions: raw.map_or(file.additions, |h| h.added().count()),
        deletions: raw.map_or(file.deletions, |h| h.deleted().count()),
        level: rating.level,
        verdict: rating.verdict,
        area: rating.area,
        reason: rating.reason,
        rule: rating.rule,
        off_task: None,
        patch: raw.map(RawHunk::patch).unwrap_or_default(),
    }
}

/// A change with no readable hunk still counts, so that nothing changed is ever absent from the review.
fn rate_without_hunks(file: &ScopedDiffFile) -> Rating {
    if let Some(reason) = whole_file_mechanical(file) {
        return Rating::mechanical("Mechanical", reason);
    }
    if is_security_path(&file.path) {
        return Rating::always("Security and access", ReviewLevel::Critical, "it touches security or access");
    }
    if !file.is_binary && file.additions + file.deletions > 0 {
        return Rating::always("Unreadable changes", ReviewLevel::Critical, "its changes could not be read");
    }
    Rating::by_level("Files without text changes", ReviewLevel::Low)
}

pub fn build_review(diff: &ScopedGitDiff, guide: Option<&RepoGuide>) -> HunkReview {
    let raw_diff = if diff.full_diff.is_empty() { &diff.raw_diff } else { &diff.full_diff };
    let mut parsed = parse_hunks(raw_diff);
    let mut seen = HashMap::new();
    let mut hunks = Vec::new();
    for file in &diff.files {
        let raw_hunks = parsed.remove(&file.path).unwrap_or_default();
        if raw_hunks.is_empty() {
            let key = next_key(&mut seen, &file.path, &file.status);
            hunks.push(build_hunk(key, file, None, rate_without_hunks(file)));
            continue;
        }
        let added: Vec<String> = raw_hunks.iter().flat_map(|h| h.added().map(str::to_string)).collect();
        let removed_assertions = raw_hunks
            .iter()
            .flat_map(RawHunk::deleted)
            .filter(|l| is_assertion_line(l.trim()))
            .count();
        let added_assertions = added.iter().filter(|l| is_assertion_line(l.trim())).count();
        let ctx = FileContext { file, added, net_assertions_removed: removed_assertions > added_assertions };
        let whole = whole_file_mechanical(file);
        for raw in raw_hunks {
            let pieces = if file.status == "D" || whole.is_some() { vec![raw] } else { split_hunk(raw) };
            for piece in pieces {
                let body: String = piece.lines.iter().filter(|l| !l.starts_with(' ')).map(|l| format!("{l}\n")).collect();
                let rating = match whole {
                    Some(reason) => Rating::mechanical("Mechanical", reason),
                    None if file.status == "D" && is_test_path(&file.path) => {
                        Rating::always("Tests", ReviewLevel::High, "a whole test file was deleted")
                    }
                    None => rate(&ctx, &piece, guide),
                };
                let key = next_key(&mut seen, &file.path, &body);
                let mut hunk = build_hunk(key, file, Some(&piece), rating);
                if whole.is_some() {
                    hunk.patch.clear();
                }
                hunks.push(hunk);
            }
        }
    }
    HunkReview {
        guide_found: guide.is_some(),
        guide_warnings: guide.map(|g| g.warnings.clone()).unwrap_or_default(),
        hunks,
        ..Default::default()
    }
}

// ============================================================================
// Stories and payload budget
// ============================================================================

#[derive(Debug, Clone)]
pub struct StoryDraft {
    pub title: String,
    pub summary: String,
    pub keys: Vec<String>,
}

/// Groups hunks into stories. Every story has something to review; hunks outside all stories are
/// listed by the client, so none is ever dropped.
pub fn assemble_stories(review: &mut HunkReview, drafts: Vec<StoryDraft>) {
    let by_key: HashMap<&str, &ReviewHunk> = review.hunks.iter().map(|h| (h.key.as_str(), h)).collect();
    let mut claimed: HashSet<String> = HashSet::new();
    let mut drafts: Vec<StoryDraft> = drafts
        .into_iter()
        .map(|mut draft| {
            draft.keys.retain(|k| {
                by_key.get(k.as_str()).is_some_and(|h| h.verdict != HunkVerdict::Unranked) && claimed.insert(k.clone())
            });
            draft
        })
        .filter(|d| d.keys.iter().any(|k| by_key[k.as_str()].verdict == HunkVerdict::Review))
        .collect();
    claimed = drafts.iter().flat_map(|d| d.keys.iter().cloned()).collect();

    for hunk in review.hunks.iter().filter(|h| h.verdict == HunkVerdict::Review) {
        if !claimed.insert(hunk.key.clone()) {
            continue;
        }
        match drafts.iter_mut().find(|d| d.summary.is_empty() && d.title == hunk.area) {
            Some(draft) => draft.keys.push(hunk.key.clone()),
            None => drafts.push(StoryDraft {
                title: hunk.area.clone(),
                summary: String::new(),
                keys: vec![hunk.key.clone()],
            }),
        }
    }
    // Low-risk hunks stay beside the story that already covers their file.
    for hunk in &review.hunks {
        if hunk.verdict == HunkVerdict::Unranked || claimed.contains(&hunk.key) {
            continue;
        }
        let home = drafts
            .iter_mut()
            .find(|d| d.keys.iter().any(|k| by_key[k.as_str()].path == hunk.path));
        if let Some(draft) = home {
            draft.keys.push(hunk.key.clone());
        }
    }

    let order: HashMap<&str, usize> = review.hunks.iter().enumerate().map(|(i, h)| (h.key.as_str(), i)).collect();
    let mut stories: Vec<(usize, ReviewStory)> = drafts
        .into_iter()
        .map(|mut draft| {
            let mut file_level: HashMap<&str, ReviewLevel> = HashMap::new();
            let mut reviews = 0;
            for hunk in draft.keys.iter().map(|k| by_key[k.as_str()]) {
                if hunk.verdict == HunkVerdict::Review {
                    reviews += 1;
                    let level = file_level.entry(hunk.path.as_str()).or_default();
                    *level = (*level).max(hunk.level);
                }
            }
            draft.keys.sort_by_key(|k| {
                let hunk = by_key[k.as_str()];
                let level = file_level.get(hunk.path.as_str()).copied();
                (std::cmp::Reverse(level), hunk.path.clone(), order[k.as_str()])
            });
            let story = ReviewStory {
                id: String::new(),
                title: draft.title,
                summary: draft.summary,
                level: file_level.values().copied().max().unwrap_or_default(),
                hunk_keys: draft.keys,
            };
            (reviews, story)
        })
        .collect();
    stories.sort_by(|(na, a), (nb, b)| b.level.cmp(&a.level).then(nb.cmp(na)).then(a.title.cmp(&b.title)));
    review.stories = stories
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut story))| {
            story.id = format!("story-{}", i + 1);
            story
        })
        .collect();
}

/// Keeps the response bounded while making sure the hunks to read are the last ones to lose their code.
pub fn trim_patches(review: &mut HunkReview) {
    let mut order: Vec<usize> = (0..review.hunks.len()).collect();
    order.sort_by_key(|i| match review.hunks[*i].verdict {
        HunkVerdict::Review => 0,
        HunkVerdict::Unranked => 1,
        HunkVerdict::Skim => 2,
        HunkVerdict::Mechanical => 3,
    });
    let mut used = 0;
    for i in order {
        let patch = &mut review.hunks[i].patch;
        if used + patch.len() > MAX_TOTAL_PATCH_BYTES {
            patch.clear();
        } else {
            used += patch.len();
        }
    }
}

#[cfg(test)]
#[path = "review_hunks_tests.rs"]
mod tests;
