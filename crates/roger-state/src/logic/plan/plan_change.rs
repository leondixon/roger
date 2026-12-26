use super::plan_card::normalize_plan_heading;
use super::text::{
    divider_cells, heading_marker, is_blank, is_list_item, is_space, lcs, non_empty,
    normalize_newlines, trim, trim_end, trim_start, DiffOp,
};
use roger_protocol::OrchPlanEdit;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSide {
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanChangeCell {
    pub text: String,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanChangeRow {
    pub side: ChangeSide,
    pub header: bool,
    pub cells: Vec<PlanChangeCell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanChangeLine {
    Same(String),
    Changed(ChangeSide, String),
    /// Unchanged lines left out.
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanChangePart {
    Prose {
        before: String,
        after: String,
    },
    Table {
        /// Column names when they did not change; a changed header is among the rows.
        header: Option<Vec<String>>,
        rows: Vec<PlanChangeRow>,
    },
    Code {
        lang: String,
        lines: Vec<PlanChangeLine>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanChangeSection {
    pub heading: Option<String>,
    pub parts: Vec<PlanChangePart>,
}

const CONTEXT_LINES: usize = 2;
const REWRITE_RATIO: f64 = 0.6;

// --- Blocks ----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Heading,
    List,
    Paragraph,
    Table,
    Code,
}

struct Block {
    kind: BlockKind,
    start: usize,
    end: usize,
    text: String,
}

fn join_trimmed(lines: &[&str]) -> String {
    let lines: Vec<&str> = lines.iter().map(|line| trim_end(line)).collect();
    lines.join("\n")
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| is_space(*c)).count()
}

/// The run of fence characters that opens a code block, and the text after it.
fn fence_open(line: &str) -> Option<(&str, &str)> {
    let line = trim_start(line);
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let rest = line.trim_start_matches(mark);
    let run = &line[..line.len() - rest.len()];
    (run.len() >= 3 && !(mark == '`' && rest.contains('`'))).then_some((run, rest))
}

fn closes_fence(line: &str, fence: &str) -> bool {
    let run = trim(line);
    run.len() >= fence.len() && run.chars().all(|c| fence.starts_with(c))
}

fn heading_level(line: &str) -> Option<usize> {
    let (level, rest) = heading_marker(trim_start(line), 6)?;
    (!is_blank(rest)).then_some(level)
}

fn is_table_line(line: &str) -> bool {
    trim_start(line).starts_with('|')
}

fn starts_block(line: &str) -> bool {
    fence_open(line).is_some()
        || heading_level(line).is_some()
        || is_table_line(line)
        || is_list_item(line)
}

fn scan_blocks(lines: &[&str]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if is_blank(line) {
            at += 1;
            continue;
        }
        let start = at;
        let rest = &lines[at + 1..];
        let following =
            |pred: &dyn Fn(&str) -> bool| rest.iter().take_while(|line| pred(line)).count();
        let (kind, more) = if let Some((fence, _)) = fence_open(line) {
            let body = following(&|line| !closes_fence(line, fence));
            (BlockKind::Code, rest.len().min(body + 1))
        } else if heading_level(line).is_some() {
            (BlockKind::Heading, 0)
        } else if is_table_line(line) {
            (BlockKind::Table, following(&is_table_line))
        } else {
            let is_list = is_list_item(line);
            let more = following(&|next| {
                !is_blank(next)
                    && !starts_block(next)
                    && (!is_list || indent_of(next) > indent_of(line))
            });
            let kind = if is_list {
                BlockKind::List
            } else {
                BlockKind::Paragraph
            };
            (kind, more)
        };
        at += 1 + more;
        blocks.push(Block {
            kind,
            start,
            end: at - 1,
            text: join_trimmed(&lines[start..at]),
        });
    }
    blocks
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChunkKind {
    Prose,
    Table,
    Code,
}

struct Chunk {
    kind: ChunkKind,
    text: String,
}

fn to_chunks(blocks: &[&Block]) -> Vec<Chunk> {
    let mut chunks: Vec<Chunk> = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let kind = match block.kind {
            BlockKind::Table => ChunkKind::Table,
            BlockKind::Code => ChunkKind::Code,
            BlockKind::Heading | BlockKind::List | BlockKind::Paragraph => ChunkKind::Prose,
        };
        match chunks.last_mut() {
            Some(last) if kind == ChunkKind::Prose && last.kind == ChunkKind::Prose => {
                let same_list =
                    block.kind == BlockKind::List && blocks[at - 1].kind == BlockKind::List;
                last.text.push_str(if same_list { "\n" } else { "\n\n" });
                last.text.push_str(&block.text);
            }
            _ => chunks.push(Chunk {
                kind,
                text: block.text.clone(),
            }),
        }
    }
    chunks
}

// --- Parts -----------------------------------------------------------------------

fn is_change(op: &DiffOp) -> bool {
    !matches!(op, DiffOp::Eq(..))
}

/// Indices of the old and new items in each stretch of changes.
fn changed_runs(ops: &[DiffOp]) -> Vec<(Vec<usize>, Vec<usize>)> {
    ops.split(|op| !is_change(op))
        .filter(|run| !run.is_empty())
        .map(|run| {
            let (mut removed, mut added) = (Vec::new(), Vec::new());
            for op in run {
                match op {
                    DiffOp::Del(i) => removed.push(*i),
                    DiffOp::Add(j) => added.push(*j),
                    DiffOp::Eq(..) => {}
                }
            }
            (removed, added)
        })
        .collect()
}

fn split_table_row(line: &str) -> Vec<&str> {
    let row = trim(line);
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    row.split('|').map(trim).collect()
}

fn parse_table(text: &str) -> (Option<Vec<&str>>, Vec<Vec<&str>>) {
    if text.is_empty() {
        return (None, Vec::new());
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let headed = lines
        .get(1)
        .is_some_and(|line| divider_cells(line).is_some());
    let header = headed.then(|| split_table_row(lines[0]));
    let body = &lines[if headed { 2 } else { 0 }..];
    (
        header,
        body.iter().map(|row| split_table_row(row)).collect(),
    )
}

#[derive(PartialEq)]
struct TableRow<'a> {
    header: bool,
    cells: Vec<&'a str>,
}

fn change_row(side: ChangeSide, row: &TableRow<'_>, other: Option<&TableRow<'_>>) -> PlanChangeRow {
    let replaced =
        other.filter(|other| other.header == row.header && other.cells.len() == row.cells.len());
    let cells = row
        .cells
        .iter()
        .enumerate()
        .map(|(at, text)| PlanChangeCell {
            text: text.to_string(),
            changed: replaced.is_some_and(|other| other.cells[at] != *text),
        });
    PlanChangeRow {
        side,
        header: row.header,
        cells: cells.collect(),
    }
}

fn table_part(before: &str, after: &str) -> Option<PlanChangePart> {
    let (old_header, old_body) = parse_table(before);
    let (new_header, new_body) = parse_table(after);
    if let (Some(old), Some(new)) = (&old_header, &new_header) {
        if old.len() != new.len() {
            return Some(prose_part(before, after));
        }
    }
    let same_header = old_header.is_some() && old_header == new_header;
    let shared_header = new_header
        .as_ref()
        .filter(|_| same_header)
        .map(|cells| cells.iter().map(ToString::to_string).collect());
    let row = |header| move |cells| TableRow { header, cells };
    let old_header = old_header.filter(|_| !same_header).map(row(true));
    let new_header = new_header.filter(|_| !same_header).map(row(true));
    let old: Vec<_> = old_header
        .into_iter()
        .chain(old_body.into_iter().map(row(false)))
        .collect();
    let new: Vec<_> = new_header
        .into_iter()
        .chain(new_body.into_iter().map(row(false)))
        .collect();

    let mut rows = Vec::new();
    for (removed, added) in changed_runs(&lcs(&old, &new)) {
        for at in 0..removed.len().max(added.len()) {
            let before = removed.get(at).map(|i| &old[*i]);
            let after = added.get(at).map(|j| &new[*j]);
            rows.extend(before.map(|row| change_row(ChangeSide::Removed, row, after)));
            rows.extend(after.map(|row| change_row(ChangeSide::Added, row, before)));
        }
    }
    (!rows.is_empty()).then_some(PlanChangePart::Table {
        header: shared_header,
        rows,
    })
}

#[derive(Default)]
struct CodeBlock<'a> {
    lang: &'a str,
    opening: Option<&'a str>,
    body: Vec<&'a str>,
    all: Vec<&'a str>,
}

fn parse_code(text: &str) -> CodeBlock<'_> {
    if text.is_empty() {
        return CodeBlock::default();
    }
    let all: Vec<&str> = text.split('\n').collect();
    let Some((fence, info)) = fence_open(all[0]) else {
        return CodeBlock {
            body: all.clone(),
            all,
            ..CodeBlock::default()
        };
    };
    let closed = all.len() > 1 && closes_fence(all[all.len() - 1], fence);
    let body_end = if closed { all.len() - 1 } else { all.len() };
    CodeBlock {
        lang: trim(info).split(is_space).next().unwrap_or_default(),
        opening: Some(all[0]),
        body: all[1..body_end].to_vec(),
        all,
    }
}

/// The changed lines with a little context, without the indentation they all share.
fn with_context(ops: &[DiffOp], old: &[&str], new: &[&str]) -> Vec<PlanChangeLine> {
    let shown: Vec<Option<&str>> = ops
        .iter()
        .enumerate()
        .map(|(at, op)| {
            let nearby = at.saturating_sub(CONTEXT_LINES)..ops.len().min(at + CONTEXT_LINES + 1);
            ops[nearby].iter().any(is_change).then(|| match op {
                DiffOp::Del(i) => old[*i],
                DiffOp::Eq(_, j) | DiffOp::Add(j) => new[*j],
            })
        })
        .collect();
    let text_lines = shown.iter().flatten().filter(|line| !is_blank(line));
    let shared = text_lines.map(|line| indent_of(line)).min().unwrap_or(0);

    let mut lines = Vec::new();
    for (op, line) in ops.iter().zip(shown) {
        let Some(line) = line else {
            if lines.last() != Some(&PlanChangeLine::Gap) {
                lines.push(PlanChangeLine::Gap);
            }
            continue;
        };
        let text = line.chars().skip(shared).collect();
        lines.push(match op {
            DiffOp::Eq(..) => PlanChangeLine::Same(text),
            DiffOp::Del(_) => PlanChangeLine::Changed(ChangeSide::Removed, text),
            DiffOp::Add(_) => PlanChangeLine::Changed(ChangeSide::Added, text),
        });
    }
    lines
}

fn code_part(before: &str, after: &str) -> Option<PlanChangePart> {
    let (old, new) = (parse_code(before), parse_code(after));
    // why: fence lines are noise unless they are what changed, such as the language.
    let reopened = old.opening.is_some() && new.opening.is_some() && old.opening != new.opening;
    let (mut old_lines, mut new_lines) = if reopened {
        (&old.all, &new.all)
    } else {
        (&old.body, &new.body)
    };
    let mut ops = lcs(old_lines, new_lines);
    if !ops.iter().any(is_change) {
        (old_lines, new_lines) = (&old.all, &new.all);
        ops = lcs(old_lines, new_lines);
    }
    let lang = non_empty(Some(new.lang)).unwrap_or(old.lang);
    ops.iter().any(is_change).then(|| PlanChangePart::Code {
        lang: lang.to_string(),
        lines: with_context(&ops, old_lines, new_lines),
    })
}

fn prose_part(before: &str, after: &str) -> PlanChangePart {
    PlanChangePart::Prose {
        before: before.to_string(),
        after: after.to_string(),
    }
}

fn chunk_part(kind: ChunkKind, before: &str, after: &str) -> Option<PlanChangePart> {
    match kind {
        ChunkKind::Prose => Some(prose_part(before, after)),
        ChunkKind::Table => table_part(before, after),
        ChunkKind::Code => code_part(before, after),
    }
}

fn diff_blocks(old: &[Block], new: &[Block]) -> Vec<PlanChangePart> {
    fn texts(blocks: &[Block]) -> Vec<&str> {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }
    fn kinds(chunks: &[Chunk]) -> Vec<ChunkKind> {
        chunks.iter().map(|chunk| chunk.kind).collect()
    }
    let mut parts = Vec::new();
    for (removed, added) in changed_runs(&lcs(&texts(old), &texts(new))) {
        let removed: Vec<&Block> = removed.into_iter().map(|i| &old[i]).collect();
        let added: Vec<&Block> = added.into_iter().map(|j| &new[j]).collect();
        let (removed, added) = (to_chunks(&removed), to_chunks(&added));
        for op in lcs(&kinds(&removed), &kinds(&added)) {
            parts.extend(match op {
                DiffOp::Eq(i, j) => chunk_part(added[j].kind, &removed[i].text, &added[j].text),
                DiffOp::Del(i) => chunk_part(removed[i].kind, &removed[i].text, ""),
                DiffOp::Add(j) => chunk_part(added[j].kind, "", &added[j].text),
            });
        }
    }
    parts
}

// --- Edits that are not in the plan ------------------------------------------------

/// Text of a `- item` line after its dash.
fn dash_item(line: &str) -> Option<&str> {
    trim_start(line)
        .strip_prefix('-')
        .filter(|rest| rest.starts_with(is_space))
}

fn has_config_key(line: &str) -> bool {
    let starts_with_key = |text: &str| {
        text.split_once(':').is_some_and(|(key, value)| {
            !key.is_empty()
                && !key.contains(is_space)
                && (value.is_empty() || value.starts_with(is_space))
        })
    };
    starts_with_key(trim_start(line))
        || dash_item(line).is_some_and(|item| starts_with_key(trim_start(item)))
}

fn is_config_line(line: &str) -> bool {
    has_config_key(line) || dash_item(line).is_some() || trim_start(line).starts_with('#')
}

fn non_blank_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').filter(|line| !is_blank(line))
}

// why: an edit that is not in the plan has no fence around it to say it is code, so YAML-shaped
// text is inferred.
fn loose_blocks(edit: &OrchPlanEdit) -> [Vec<Block>; 2] {
    let sides = [&edit.before, &edit.after];
    let is_config = |text: &str| non_blank_lines(text).all(is_config_line);
    let has_config = sides.iter().any(|text| {
        non_blank_lines(text).count() >= 2
            && is_config(text)
            && non_blank_lines(text).any(has_config_key)
    });
    sides.map(|text| {
        if !has_config || is_blank(text) || !is_config(text) {
            return scan_blocks(&text.split('\n').collect::<Vec<_>>());
        }
        let lines: Vec<&str> = text.trim_matches('\n').split('\n').collect();
        vec![Block {
            kind: BlockKind::Code,
            start: 0,
            end: lines.len() - 1,
            text: join_trimmed(&lines),
        }]
    })
}

// --- Preview ---------------------------------------------------------------------

struct LocatedEdit {
    edit: OrchPlanEdit,
    at: usize,
}

impl LocatedEdit {
    fn end(&self) -> usize {
        self.at + self.edit.before.len()
    }
}

struct Region {
    start: usize,
    end: usize,
    items: Vec<LocatedEdit>,
}

/// Byte offset of the text an edit replaces, looking inside its named section first.
fn locate(plan: &str, blocks: &[Block], offsets: &[usize], edit: &OrchPlanEdit) -> Option<usize> {
    if edit.before.is_empty() {
        return None;
    }
    let wanted = normalize_plan_heading(trim(edit.section_heading.as_deref().unwrap_or_default()));
    if !wanted.is_empty() {
        let headings: Vec<(&Block, usize)> = blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Heading)
            .filter_map(|block| Some((block, heading_level(&block.text)?)))
            .collect();
        for (at, (heading, level)) in headings.iter().enumerate() {
            if normalize_plan_heading(trim(&heading.text)) != wanted {
                continue;
            }
            let next = headings[at + 1..].iter().find(|(_, other)| other <= level);
            let limit = next.map_or(plan.len(), |(block, _)| offsets[block.start]);
            let section = &plan[offsets[heading.start]..limit];
            if let Some(found) = section.find(&edit.before) {
                return Some(offsets[heading.start] + found);
            }
        }
    }
    plan.find(&edit.before)
}

fn apply_edits(text: &str, base: usize, items: &[LocatedEdit]) -> String {
    let mut out = text.to_string();
    for item in items.iter().rev() {
        let (mut from, mut to) = (item.at - base, item.end() - base);
        // why: a blank line left where whole lines were removed would split a table or list in two.
        if item.edit.after.is_empty() && (from == 0 || out[..from].ends_with('\n')) {
            if out[to..].starts_with('\n') {
                to += 1;
            } else if to == out.len() && from > 0 {
                from -= 1;
            }
        }
        out.replace_range(from..to, &item.edit.after);
    }
    out
}

fn clean_heading(raw: &str) -> String {
    let text = trim_start(trim(raw).trim_start_matches('#'));
    let open = text.trim_end_matches('#');
    let text = if open.ends_with(is_space) { open } else { text };
    trim(&text.replace("**", "").replace('`', "")).to_string()
}

fn heading_key(heading: Option<&str>) -> String {
    let heading = heading.unwrap_or_default();
    let key = normalize_plan_heading(heading);
    if key.is_empty() {
        heading.to_string()
    } else {
        key
    }
}

fn add_to_section(
    sections: &mut Vec<PlanChangeSection>,
    raw_heading: Option<&str>,
    parts: Vec<PlanChangePart>,
) {
    let heading = raw_heading.map(clean_heading).filter(|h| !h.is_empty());
    let key = heading_key(heading.as_deref());
    match sections
        .iter_mut()
        .find(|section| heading_key(section.heading.as_deref()) == key)
    {
        Some(section) => section.parts.extend(parts),
        None => sections.push(PlanChangeSection { heading, parts }),
    }
}

/// Turns a drafted change into whole-block differences. Each edit quotes as little of the plan as
/// possible, so the plan itself supplies the surrounding paragraph, table or code fence. This
/// scans the whole plan: keep the result, and do not call it per frame.
pub fn build_plan_change_preview(
    plan_markdown: &str,
    edits: &[OrchPlanEdit],
) -> Vec<PlanChangeSection> {
    let plan = normalize_newlines(plan_markdown);
    let lines: Vec<&str> = plan.split('\n').collect();
    let blocks = scan_blocks(&lines);
    let mut offsets = Vec::with_capacity(lines.len());
    let mut offset = 0;
    for line in &lines {
        offsets.push(offset);
        offset += line.len() + 1;
    }
    let line_at = |offset: usize| offsets.partition_point(|start| *start <= offset) - 1;

    let mut located: Vec<LocatedEdit> = Vec::new();
    let mut loose = Vec::new();
    for raw in edits {
        let edit = OrchPlanEdit {
            section_heading: raw.section_heading.clone(),
            before: normalize_newlines(&raw.before).into_owned(),
            after: normalize_newlines(&raw.after).into_owned(),
        };
        let free = locate(&plan, &blocks, &offsets, &edit).filter(|at| {
            let end = at + edit.before.len();
            !located
                .iter()
                .any(|other| *at < other.end() && other.at < end)
        });
        match free {
            Some(at) => located.push(LocatedEdit { edit, at }),
            None => loose.push(edit),
        }
    }
    located.sort_by_key(|item| item.at);

    let mut regions: Vec<Region> = Vec::new();
    for item in located {
        let mut start = line_at(item.at);
        let mut end = line_at(item.end() - 1);
        for block in &blocks {
            if block.start <= end && block.end >= start {
                start = start.min(block.start);
                end = end.max(block.end);
            }
        }
        match regions.last_mut() {
            Some(previous) if start <= previous.end => {
                previous.end = previous.end.max(end);
                previous.items.push(item);
            }
            _ => regions.push(Region {
                start,
                end,
                items: vec![item],
            }),
        }
    }

    let mut sections = Vec::new();
    for region in &regions {
        let old_lines = &lines[region.start..=region.end];
        let new_text = apply_edits(&old_lines.join("\n"), offsets[region.start], &region.items);
        let new_lines: Vec<&str> = new_text.split('\n').collect();
        let named = region
            .items
            .iter()
            .find_map(|item| non_empty(item.edit.section_heading.as_deref()));
        let above = blocks
            .iter()
            .rfind(|b| b.kind == BlockKind::Heading && b.start <= region.start)
            .map(|block| block.text.as_str());
        add_to_section(
            &mut sections,
            named.or(above),
            diff_blocks(&scan_blocks(old_lines), &scan_blocks(&new_lines)),
        );
    }
    for edit in &loose {
        let [before, after] = loose_blocks(edit);
        add_to_section(
            &mut sections,
            edit.section_heading.as_deref(),
            diff_blocks(&before, &after),
        );
    }
    sections
}

// --- Marks -----------------------------------------------------------------------

/// Byte range to highlight on each side of a change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedText {
    pub before: Option<Range<usize>>,
    pub after: Option<Range<usize>>,
}

fn word_ranges(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let start = text.len() - trim_start(&text[at..]).len();
        let end = text[start..]
            .find(is_space)
            .map_or(text.len(), |n| start + n);
        if start < end {
            words.push(start..end);
        }
        at = end;
    }
    words
}

/// The one changed stretch on each side of two rendered passages. Nothing is marked on a rewrite.
pub fn changed_text_ranges(before: &str, after: &str) -> ChangedText {
    let (old, new) = (word_ranges(before), word_ranges(after));
    if old.is_empty() || new.is_empty() {
        return ChangedText::default();
    }
    let same =
        |(a, b): &(&Range<usize>, &Range<usize>)| before[a.start..a.end] == after[b.start..b.end];
    let prefix = old.iter().zip(&new).take_while(same).count();
    let rest = old[prefix..].iter().rev().zip(new[prefix..].iter().rev());
    let suffix = rest.take_while(same).count();

    let longest = old.len().max(new.len());
    if (longest - prefix - suffix) as f64 > longest as f64 * REWRITE_RATIO {
        return ChangedText::default();
    }
    let stretch = |words: &[Range<usize>]| {
        let changed = &words[prefix..words.len() - suffix];
        Some(changed.first()?.start..changed.last()?.end)
    };
    ChangedText {
        before: stretch(&old),
        after: stretch(&new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# Plan: Slack app

## Install

The workspace admin installs the app once. Only the **bot token** is stored, and it never expires.

Nothing else changes.

## Tokens

| Token | Who | Scope |
| --- | --- | --- |
| Bot | Admin | `chat:write` |
| User | Member | `search:read` |

## Manifest

```yaml
settings:
  org_deploy_enabled: false
  socket_mode_enabled: false
  interactivity_enabled: false
  is_hosted: false
  function_runtime: remote
  long_description: none
  token_rotation_enabled: false
oauth_config:
  scopes:
    bot:
      - chat:write
      - channels:read
      - users:read
      - files:read
```
";

    fn edit(before: &str, after: &str) -> OrchPlanEdit {
        OrchPlanEdit {
            section_heading: None,
            before: before.to_string(),
            after: after.to_string(),
        }
    }

    fn edit_in(heading: &str, before: &str, after: &str) -> OrchPlanEdit {
        OrchPlanEdit {
            section_heading: Some(heading.to_string()),
            ..edit(before, after)
        }
    }

    fn only_part(plan: &str, edits: &[OrchPlanEdit]) -> PlanChangePart {
        let mut sections = build_plan_change_preview(plan, edits);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].parts.len(), 1);
        sections.remove(0).parts.remove(0)
    }

    fn prose(plan: &str, edits: &[OrchPlanEdit]) -> (String, String) {
        match only_part(plan, edits) {
            PlanChangePart::Prose { before, after } => (before, after),
            part => panic!("expected prose, got {part:?}"),
        }
    }

    fn table(edits: &[OrchPlanEdit]) -> (Option<Vec<String>>, Vec<PlanChangeRow>) {
        match only_part(PLAN, edits) {
            PlanChangePart::Table { header, rows } => (header, rows),
            part => panic!("expected a table, got {part:?}"),
        }
    }

    fn code(edits: &[OrchPlanEdit]) -> (String, Vec<PlanChangeLine>) {
        match only_part(PLAN, edits) {
            PlanChangePart::Code { lang, lines } => (lang, lines),
            part => panic!("expected code, got {part:?}"),
        }
    }

    fn removed(text: &str) -> PlanChangeLine {
        PlanChangeLine::Changed(ChangeSide::Removed, text.to_string())
    }

    fn added(text: &str) -> PlanChangeLine {
        PlanChangeLine::Changed(ChangeSide::Added, text.to_string())
    }

    fn changed_lines(edit: OrchPlanEdit) -> Vec<PlanChangeLine> {
        let (_, mut lines) = code(&[edit]);
        lines.retain(|line| matches!(line, PlanChangeLine::Changed(..)));
        lines
    }

    fn changed_flags(rows: &[PlanChangeRow]) -> Vec<(ChangeSide, bool, Vec<bool>)> {
        rows.iter()
            .map(|row| {
                let flags = row.cells.iter().map(|cell| cell.changed).collect();
                (row.side, row.header, flags)
            })
            .collect()
    }

    fn token_header() -> Option<Vec<String>> {
        Some(["Token", "Who", "Scope"].map(str::to_string).to_vec())
    }

    #[test]
    fn expands_a_fragment_to_its_paragraph() {
        assert_eq!(
            build_plan_change_preview(PLAN, &[edit("installs the app once", "installs it")]),
            [PlanChangeSection {
                heading: Some("Install".to_string()),
                parts: vec![prose_part(
                    "The workspace admin installs the app once. Only the **bot token** is stored, and it never expires.",
                    "The workspace admin installs it. Only the **bot token** is stored, and it never expires.",
                )],
            }]
        );
    }

    #[test]
    fn shows_two_edits_to_one_paragraph_once() {
        let edits = [
            edit("never expires", "expires yearly"),
            edit("installs the app once", "installs it"),
        ];
        assert_eq!(
            prose(PLAN, &edits).1,
            "The workspace admin installs it. Only the **bot token** is stored, and it expires yearly."
        );
    }

    #[test]
    fn shows_a_header_change_as_header_rows() {
        let (header, rows) = table(&[edit("| Who |", "| Owner |")]);
        assert_eq!(header, None);
        assert_eq!(
            changed_flags(&rows),
            [
                (ChangeSide::Removed, true, vec![false, true, false]),
                (ChangeSide::Added, true, vec![false, true, false])
            ]
        );
    }

    #[test]
    fn marks_only_the_changed_cell_of_a_row() {
        let (header, rows) = table(&[edit("`search:read`", "`search:write`")]);
        let row = |side, scope: &str| PlanChangeRow {
            side,
            header: false,
            cells: [("User", false), ("Member", false), (scope, true)]
                .map(|(text, changed)| PlanChangeCell {
                    text: text.to_string(),
                    changed,
                })
                .to_vec(),
        };
        assert_eq!(header, token_header());
        assert_eq!(
            rows,
            [
                row(ChangeSide::Removed, "`search:read`"),
                row(ChangeSide::Added, "`search:write`")
            ]
        );
    }

    #[test]
    fn shows_only_the_row_when_a_whole_row_is_removed() {
        let (header, rows) = table(&[edit("| Bot | Admin | `chat:write` |", "")]);
        assert_eq!(header, token_header());
        assert_eq!(rows[0].cells[0].text, "Bot");
        assert_eq!(
            changed_flags(&rows),
            [(ChangeSide::Removed, false, vec![false; 3])]
        );
    }

    #[test]
    fn draws_both_tables_when_the_column_count_changes() {
        let before = "| Token | Who | Scope |\n| --- | --- | --- |";
        let after = "| Token | Who |\n| --- | --- |";
        let (before, after) = prose(PLAN, &[edit(before, after)]);
        assert!(before.contains("| Token | Who | Scope |"));
        assert!(after.contains("| Token | Who |\n"));
    }

    #[test]
    fn shows_edits_in_one_fence_as_one_part_with_context() {
        let (lang, lines) = code(&[
            edit("org_deploy_enabled: false", "org_deploy_enabled: true"),
            edit(
                "token_rotation_enabled: false",
                "token_rotation_enabled: true",
            ),
            edit("- files:read", "- files:write"),
        ]);
        let same = |text: &str| PlanChangeLine::Same(text.to_string());
        assert_eq!(lang, "yaml");
        assert_eq!(
            lines,
            [
                same("settings:"),
                removed("  org_deploy_enabled: false"),
                added("  org_deploy_enabled: true"),
                same("  socket_mode_enabled: false"),
                same("  interactivity_enabled: false"),
                PlanChangeLine::Gap,
                same("  function_runtime: remote"),
                same("  long_description: none"),
                removed("  token_rotation_enabled: false"),
                added("  token_rotation_enabled: true"),
                same("oauth_config:"),
                same("  scopes:"),
                PlanChangeLine::Gap,
                same("      - channels:read"),
                same("      - users:read"),
                removed("      - files:read"),
                added("      - files:write"),
            ]
        );
    }

    #[test]
    fn shows_an_indentation_change_without_the_shared_indentation() {
        assert_eq!(
            changed_lines(edit("      - users:read", "    - users:read")),
            [removed("  - users:read"), added("- users:read")]
        );
    }

    #[test]
    fn shows_a_changed_fence_language_alone_or_with_the_body() {
        assert_eq!(
            changed_lines(edit("```yaml", "```yml")),
            [removed("```yaml"), added("```yml")]
        );
        assert_eq!(
            changed_lines(edit(
                "```yaml\nsettings:\n  org_deploy_enabled: false",
                "```yml\nsettings:\n  org_deploy_enabled: true"
            )),
            [
                removed("```yaml"),
                added("```yml"),
                removed("  org_deploy_enabled: false"),
                added("  org_deploy_enabled: true")
            ]
        );
    }

    #[test]
    fn still_shows_an_edit_that_is_not_in_the_plan() {
        assert_eq!(
            build_plan_change_preview(PLAN, &[edit_in("Rollout", "Gone text.", "New text.")]),
            [PlanChangeSection {
                heading: Some("Rollout".to_string()),
                parts: vec![prose_part("Gone text.", "New text.")],
            }]
        );
    }

    #[test]
    fn treats_a_loose_yaml_addition_as_code() {
        let yaml = "features:\n  bot_user:\n    display_name: Roger";
        assert_eq!(
            code(&[edit("", yaml)]).1,
            [
                added("features:"),
                added("  bot_user:"),
                added("    display_name: Roger")
            ]
        );
        let text = "Note: this\nis prose";
        assert_eq!(prose(PLAN, &[edit("", text)]).1, text);
    }

    #[test]
    fn gives_loose_table_rows_no_header() {
        let (header, rows) = table(&[edit("", "| App | Admin | none |")]);
        assert_eq!(header, None);
        assert_eq!(
            changed_flags(&rows),
            [(ChangeSide::Added, false, vec![false; 3])]
        );
    }

    #[test]
    fn groups_edits_under_the_same_heading() {
        let sections = build_plan_change_preview(
            PLAN,
            &[
                edit_in("Install", "Nothing else changes.", "Nothing else moves."),
                edit_in("## Install", "", "A new step."),
                edit_in("Install", "installs the app once", "installs it"),
            ],
        );
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading.as_deref(), Some("Install"));
        assert_eq!(sections[0].parts.len(), 3);
    }

    #[test]
    fn looks_inside_the_named_section_first() {
        let plan = "## One\n\nShared line.\n\n## Two\n\nShared line. Extra.";
        let edits = [edit_in("Two", "Shared line.", "Changed.")];
        assert_eq!(prose(plan, &edits).1, "Changed. Extra.");
    }

    #[test]
    fn shows_a_bold_only_change() {
        let (before, after) = prose(PLAN, &[edit("**bot token**", "bot token")]);
        assert!(before.contains("**bot token**"));
        assert!(!after.contains("**"));
    }

    #[test]
    fn shows_one_sided_text_on_one_side() {
        assert_eq!(
            only_part(PLAN, &[edit("", "One more step.")]),
            prose_part("", "One more step.")
        );
        assert_eq!(
            only_part(PLAN, &[edit("Nothing else changes.", "")]),
            prose_part("Nothing else changes.", "")
        );
    }

    #[test]
    fn keeps_the_section_when_only_spacing_changes() {
        let spacing = edit("expires.\n\nNothing", "expires.\n\n\nNothing");
        assert_eq!(
            build_plan_change_preview(PLAN, &[spacing]),
            [PlanChangeSection {
                heading: Some("Install".to_string()),
                parts: vec![],
            }]
        );
    }

    #[test]
    fn edits_multibyte_text() {
        let edits = [edit("öffnet", "schließt")];
        assert_eq!(
            prose("## Über\n\nDas Café öffnet früh.", &edits).1,
            "Das Café schließt früh."
        );
    }

    fn marked<'a>(before: &'a str, after: &'a str) -> (Option<&'a str>, Option<&'a str>) {
        let changed = changed_text_ranges(before, after);
        (
            changed.before.map(|range| &before[range]),
            changed.after.map(|range| &after[range]),
        )
    }

    #[test]
    fn marks_one_stretch_on_each_side() {
        assert_eq!(
            marked(
                "one two three four five six seven eight nine ten",
                "one two THREE four FIVE six seven eight nine ten"
            ),
            (Some("three four five"), Some("THREE four FIVE"))
        );
        assert_eq!(
            marked(
                "Only the bot token is stored for the whole workspace today.",
                "Only your user token (xoxp-) is stored for the whole workspace today."
            ),
            (Some("the bot token"), Some("your user token (xoxp-)"))
        );
    }

    #[test]
    fn marks_only_the_added_words_of_an_insertion() {
        assert_eq!(
            marked("install the app", "install the Slack app"),
            (None, Some("Slack"))
        );
    }

    #[test]
    fn marks_nothing_on_a_rewrite_or_an_empty_side() {
        assert_eq!(
            marked(
                "the admin installs it once",
                "every member connects their own account"
            ),
            (None, None)
        );
        assert_eq!(marked(" ", "new"), (None, None));
    }
}
