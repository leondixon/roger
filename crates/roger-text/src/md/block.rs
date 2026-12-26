use super::inline::{
    format_inline, format_table_cell, plain_inline_text, protect_literals, replace_mentions,
    strip_slot_markers, Slots,
};
use super::links::sanitize_image_src;
use super::{regex, Block, CellAlign, Inline, ListItem, MdOptions, Slide};
use crate::AlertKind;
use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

const BLANK: [char; 2] = [' ', '\t'];

fn indent_width(ws: &str) -> usize {
    ws.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum()
}

fn leading_blank(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches(BLANK).len()]
}

fn line_indent(line: &str) -> usize {
    indent_width(leading_blank(line))
}

fn dedent(line: &str, width: usize) -> &str {
    let mut removed = 0;
    let mut at = 0;
    for c in leading_blank(line).chars() {
        if removed >= width {
            break;
        }
        removed += if c == '\t' { 2 } else { 1 };
        at += 1;
    }
    &line[at..]
}

fn is_rule(line: &str) -> bool {
    let mut marks = line.chars().filter(|c| !c.is_whitespace());
    let Some(first) = marks.next().filter(|c| "-_*".contains(*c)) else {
        return false;
    };
    let mut count = 1;
    marks.all(|c| {
        count += 1;
        c == first
    }) && count >= 3
}

/// Level and content of a trimmed `## heading ##` line.
pub(super) fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let rest = &line[hashes..];
    if !(1..=6).contains(&hashes) || !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let content = rest.trim();
    let open = content.trim_end_matches('#');
    let closed = open.len() < content.len() && open.ends_with(char::is_whitespace);
    let content = if closed { open.trim_end() } else { content };
    (!content.is_empty()).then_some((hashes as u8, content))
}

struct Marker<'t> {
    text: &'t str,
    gap: usize,
    rest: &'t str,
}

/// Length of a `-` or `12.` list marker at the start of `text`.
fn marker_len(text: &str) -> Option<usize> {
    if text.starts_with(['-', '*', '+']) {
        return Some(1);
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    ((1..=9).contains(&digits) && text[digits..].starts_with(['.', ')'])).then_some(digits + 1)
}

fn list_marker(line: &str) -> Option<Marker<'_>> {
    let body = line.trim_start_matches(BLANK);
    let (text, after) = body.split_at(marker_len(body)?);
    let rest = after.trim_start();
    if rest.len() == after.len() || is_rule(line) {
        return None;
    }
    Some(Marker {
        text,
        gap: after.len() - rest.len(),
        rest,
    })
}

pub(super) fn is_list_item(line: &str) -> bool {
    list_marker(line).is_some()
}

fn quote_content(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('>')?;
    let mut chars = rest.chars();
    Some(match chars.next() {
        Some(c) if c.is_whitespace() => chars.as_str(),
        _ => rest,
    })
}

pub(super) struct Fence<'t> {
    marker: &'t str,
    lang: &'t str,
    /// Blockquote markers before the fence.
    quote: &'t str,
    /// Indentation and list markers before the fence.
    lead: &'t str,
}

impl Fence<'_> {
    fn is_top_level(&self) -> bool {
        self.quote.is_empty() && self.lead.trim().is_empty()
    }
}

pub(super) fn fence_open(line: &str) -> Option<Fence<'_>> {
    let mut quote_end = 0;
    while let Some(rest) = line[quote_end..].trim_start_matches(BLANK).strip_prefix('>') {
        quote_end = line.len() - rest.len();
    }
    let mut rest = line[quote_end..].trim_start_matches(BLANK);
    while let Some(after) = marker_len(rest).map(|len| &rest[len..]) {
        let next = after.trim_start_matches(BLANK);
        if next.len() == after.len() {
            break;
        }
        rest = next;
    }
    let mark = rest.chars().next().filter(|c| "`~".contains(*c))?;
    let info = rest.trim_start_matches(mark);
    let marker = &rest[..rest.len() - info.len()];
    if marker.len() < 3 || (mark == '`' && info.contains('`')) {
        return None;
    }
    Some(Fence {
        marker,
        lang: info.split_whitespace().next().unwrap_or_default(),
        quote: &line[..quote_end],
        lead: &line[quote_end..line.len() - rest.len()],
    })
}

/// Line content past the fence's blockquote markers, or `None` once the quote has ended.
fn unquote<'t>(line: &'t str, fence: &Fence) -> Option<&'t str> {
    let mut rest = line;
    for _ in 0..fence.quote.matches('>').count() {
        rest = rest.trim_start_matches(BLANK).strip_prefix('>')?;
    }
    Some(if fence.quote.is_empty() {
        rest
    } else {
        rest.strip_prefix(' ').unwrap_or(rest)
    })
}

pub(super) struct FenceSpan<'t> {
    body: Vec<&'t str>,
    pub next: usize,
    closed: bool,
}

pub(super) fn scan_fence<'t>(lines: &[&'t str], open: usize, fence: &Fence) -> FenceSpan<'t> {
    let mut body = Vec::new();
    let lead = if fence.quote.is_empty() {
        fence.lead
    } else {
        fence.lead.get(1..).unwrap_or_default()
    };
    let lead = indent_width(lead);
    for (i, line) in lines.iter().enumerate().skip(open + 1) {
        let Some(content) = unquote(line, fence) else {
            return FenceSpan {
                body,
                next: i,
                closed: true,
            };
        };
        let run = content.trim_matches(BLANK);
        if run.starts_with(fence.marker) && run.trim_start_matches(&fence.marker[..1]).is_empty() {
            return FenceSpan {
                body,
                next: i + 1,
                closed: true,
            };
        }
        body.push(dedent(content, lead));
    }
    FenceSpan {
        body,
        next: lines.len(),
        closed: false,
    }
}

/// Appends the closing marker of a fence that is still open.
pub fn close_open_fence(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let Some(fence) = fence_open(lines[i]) else {
            i += 1;
            continue;
        };
        let span = scan_fence(&lines, i, &fence);
        if !span.closed {
            let newline = if text.ends_with('\n') { "" } else { "\n" };
            return format!("{text}{newline}{}{}", fence.quote, fence.marker);
        }
        i = span.next;
    }
    text.to_string()
}

/// Indentation past its list's marker that makes a line belong to the item above it.
const LIST_CONTENT_INDENT: usize = 2;

/// Index just past the list starting at `start`: its items plus indented continuation lines,
/// nested blocks and fenced code.
pub(super) fn list_end(lines: &[&str], start: usize) -> usize {
    let base = line_indent(lines[start]);
    let mut end = start;
    let mut i = start;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if !is_list_item(line) && line_indent(line) < base + LIST_CONTENT_INDENT {
            break;
        }
        i = fence_open(line).map_or(i + 1, |fence| scan_fence(lines, i, &fence).next);
        end = i;
    }
    end
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StreamingBlocks {
    /// Top-level blocks that later text can no longer change.
    pub completed: Vec<String>,
    pub tail: String,
}

/// Splits growing Markdown into finished top-level blocks and the block still being written.
/// An open code fence and a loose list each stay in one piece.
pub fn split_streaming_blocks(input: &str) -> StreamingBlocks {
    fn flush(current: &mut Vec<&str>, completed: &mut Vec<String>) {
        let joined = current.join("\n");
        let joined = joined.trim_end_matches('\n');
        if !joined.trim().is_empty() {
            completed.push(joined.to_string());
        }
        current.clear();
    }

    let normalized = input.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut completed = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut in_list = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(fence) = fence_open(line) {
            let span = scan_fence(&lines, i, &fence);
            let standalone = fence.is_top_level()
                && !(in_list && indent_width(fence.lead) >= LIST_CONTENT_INDENT);
            if standalone {
                flush(&mut current, &mut completed);
                in_list = false;
            } else if current.is_empty() {
                in_list = is_list_item(line);
            }
            current.extend(&lines[i..span.next]);
            if standalone && span.closed && span.next < lines.len() {
                flush(&mut current, &mut completed);
            }
            i = span.next;
            continue;
        }
        if !line.trim().is_empty() {
            if current.is_empty() {
                in_list = is_list_item(line);
            }
            current.push(line);
            i += 1;
            continue;
        }
        if i == lines.len() - 1 {
            if !current.is_empty() {
                current.push(line);
            }
            break;
        }
        if current.is_empty() {
            i += 1;
            continue;
        }
        if in_list {
            match (i + 1..lines.len()).find(|&n| !lines[n].trim().is_empty()) {
                // Another item may still follow.
                None => {
                    current.push(line);
                    i += 1;
                    continue;
                }
                Some(next)
                    if is_list_item(lines[next])
                        || line_indent(lines[next]) >= LIST_CONTENT_INDENT =>
                {
                    current.push("");
                    i = next;
                    continue;
                }
                Some(_) => {}
            }
        }
        flush(&mut current, &mut completed);
        in_list = false;
        i += 1;
    }
    let tail = current.join("\n");
    StreamingBlocks {
        completed,
        tail: if tail.trim().is_empty() {
            String::new()
        } else {
            tail
        },
    }
}

/// Splits a carousel body on `<!-- slide -->` lines that are not inside a nested fence.
pub fn split_carousel_slides(body: &str) -> Vec<String> {
    let normalized = body.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut slides: Vec<Vec<&str>> = vec![Vec::new()];
    let mut i = 0;
    while i < lines.len() {
        let next = fence_open(lines[i]).map_or(i + 1, |fence| scan_fence(&lines, i, &fence).next);
        let is_separator = lines[i]
            .trim()
            .strip_prefix("<!--")
            .and_then(|l| l.strip_suffix("-->"))
            .is_some_and(|l| l.trim().eq_ignore_ascii_case("slide"));
        if is_separator {
            slides.push(Vec::new());
        } else if let Some(slide) = slides.last_mut() {
            slide.extend(&lines[i..next]);
        }
        i = next;
    }
    slides
        .iter()
        .map(|lines| lines.join("\n").trim().to_string())
        .filter(|slide| !slide.is_empty())
        .collect()
}

fn parse_slides(body: &str, opts: &MdOptions) -> Vec<Slide> {
    static IMAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^!\[([^\]]*)\]\((?:<([^>\n]+)>|((?:[^()\n]|\([^()\n]*\))+))\)$")
    });
    let opts = MdOptions {
        mentions: false,
        ..*opts
    };
    split_carousel_slides(body)
        .iter()
        .map(|slide| {
            let image = IMAGE_RE.captures(slide).ok().flatten().and_then(|c| {
                let dest = c.get(2).or(c.get(3))?.as_str();
                let src = sanitize_image_src(dest, opts.image_base_url, opts.resolve_image)?;
                Some(Slide::Image {
                    src,
                    alt: c[1].trim().to_string(),
                })
            });
            image.unwrap_or_else(|| Slide::Blocks(parse_document(slide, &opts)))
        })
        .collect()
}

fn extract_fences(text: &str, slots: &mut Slots, opts: &MdOptions) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let Some(fence) = fence_open(lines[i]) else {
            out.push(lines[i].to_string());
            i += 1;
            continue;
        };
        let mut span = scan_fence(&lines, i, &fence);
        i = span.next;
        if !span.closed && span.body.last() == Some(&"") {
            span.body.pop();
        }
        let code = span.body.join("\n");
        let block = match fence.lang.to_lowercase().as_str() {
            "carousel" => Block::Carousel(parse_slides(&code, opts)),
            "mermaid" => Block::Mermaid {
                source: code,
                closed: span.closed,
            },
            _ => Block::Code {
                lang: fence.lang.to_string(),
                code,
            },
        };
        // Quote and list prefixes stay so the block remains inside its container.
        out.push(format!("{}{}{}", fence.quote, fence.lead, slots.hold_block(block)));
    }
    out.join("\n")
}

fn is_table_separator(line: &str) -> bool {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').all(|cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.bytes().all(|b| b == b'-')
    })
}

fn split_row(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').map(str::trim).collect()
}

/// GFM needs a pipe in the delimiter row too, unless the table has a single column.
fn is_table_start(lines: &[&str], index: usize) -> bool {
    let header = lines[index];
    let Some(separator) = lines.get(index + 1) else {
        return false;
    };
    header.contains('|')
        && is_table_separator(separator)
        && (separator.contains('|') || split_row(header).len() == 1)
}

fn cell_align(cell: &str) -> CellAlign {
    match (cell.starts_with(':'), cell.ends_with(':')) {
        (true, true) => CellAlign::Center,
        (false, true) => CellAlign::Right,
        _ => CellAlign::Left,
    }
}

fn alert_kind(line: &str) -> Option<AlertKind> {
    let name = line.trim().strip_prefix("[!")?.strip_suffix(']')?;
    Some(match name.to_ascii_uppercase().as_str() {
        "NOTE" => AlertKind::Note,
        "TIP" => AlertKind::Tip,
        "IMPORTANT" => AlertKind::Important,
        "WARNING" => AlertKind::Warning,
        "CAUTION" => AlertKind::Caution,
        _ => return None,
    })
}

pub(super) fn slugify(plain: &str, used: &mut HashMap<String, usize>) -> String {
    let mut slug = String::new();
    for c in plain.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if (c == '-' || c.is_whitespace()) && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let base = if slug.is_empty() { "section" } else { slug };
    let count = used.entry(base.to_string()).or_default();
    *count += 1;
    if *count == 1 {
        base.to_string()
    } else {
        format!("{base}-{count}")
    }
}

const MAX_BLOCK_DEPTH: usize = 32;

struct BlockParser<'o> {
    slots: Slots,
    opts: &'o MdOptions<'o>,
    used_ids: HashMap<String, usize>,
}

impl BlockParser<'_> {
    fn inline(&mut self, text: &str) -> Vec<Inline> {
        format_inline(text, &mut self.slots, self.opts)
    }

    fn cells(&mut self, cells: &[&str]) -> Vec<Vec<Inline>> {
        cells
            .iter()
            .map(|cell| format_table_cell(cell, &mut self.slots, self.opts))
            .collect()
    }

    fn nested(&mut self, lines: &[&str], depth: usize) -> Vec<Block> {
        if depth >= MAX_BLOCK_DEPTH {
            return vec![Block::Paragraph(self.inline(&lines.join("\n")))];
        }
        self.blocks(lines, depth + 1)
    }

    fn blocks(&mut self, lines: &[&str], depth: usize) -> Vec<Block> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            let trimmed = line.trim();
            if trimmed.is_empty() {
                i += 1;
            } else if let Some(block) = self.slots.block(trimmed) {
                out.push(block.clone());
                i += 1;
            } else if is_rule(trimmed) {
                out.push(Block::Rule);
                i += 1;
            } else if let Some((level, content)) = heading(trimmed) {
                // Only top-level headings are listed by `extract_headings`.
                let id = (depth == 0).then(|| {
                    slugify(&plain_inline_text(content, &self.slots), &mut self.used_ids)
                });
                out.push(Block::Heading {
                    level,
                    id,
                    content: self.inline(content),
                });
                i += 1;
            } else if is_table_start(lines, i) {
                let head = split_row(line);
                let mut align: Vec<_> =
                    split_row(lines[i + 1]).into_iter().map(cell_align).collect();
                align.resize(head.len(), CellAlign::Left);
                i += 2;
                let mut rows = Vec::new();
                while let Some(row) = lines.get(i) {
                    if !row.contains('|') || self.slots.block(row).is_some() {
                        break;
                    }
                    let mut cells = split_row(row);
                    cells.resize(head.len(), "");
                    rows.push(self.cells(&cells));
                    i += 1;
                }
                out.push(Block::Table {
                    align,
                    head: self.cells(&head),
                    rows,
                });
            } else if quote_content(line).is_some() {
                let quoted: Vec<&str> =
                    lines[i..].iter().map_while(|line| quote_content(line)).collect();
                i += quoted.len();
                out.push(match alert_kind(quoted[0]) {
                    Some(kind) if quoted.len() > 1 => Block::Alert {
                        kind,
                        body: self.nested(&quoted[1..], depth),
                    },
                    _ => Block::Quote(self.nested(&quoted, depth)),
                });
            } else if is_list_item(line) {
                let end = list_end(lines, i);
                self.list(&lines[i..end], depth, &mut out);
                i = end;
            } else {
                let start = i;
                i += 1;
                while i < lines.len() && !self.starts_block(lines, i) {
                    i += 1;
                }
                let text: Vec<&str> = lines[start..i].iter().map(|l| l.trim()).collect();
                let text = text.join("\n").replace("\\\n", "\n");
                out.push(Block::Paragraph(self.inline(&text)));
            }
        }
        out
    }

    fn starts_block(&self, lines: &[&str], i: usize) -> bool {
        let line = lines[i];
        let trimmed = line.trim();
        trimmed.is_empty()
            || self.slots.block(trimmed).is_some()
            || is_rule(trimmed)
            || heading(trimmed).is_some()
            || quote_content(line).is_some()
            || is_list_item(line)
            || is_table_start(lines, i)
    }

    fn list(&mut self, lines: &[&str], depth: usize, out: &mut Vec<Block>) {
        struct Item<'t> {
            ordered: bool,
            start: u32,
            content_width: usize,
            lines: Vec<&'t str>,
        }
        let mut items: Vec<Item> = Vec::new();
        let mut base = line_indent(lines[0]);
        for line in lines {
            let indent = line_indent(line);
            let marker = list_marker(line)
                .filter(|_| items.is_empty() || indent < base + LIST_CONTENT_INDENT);
            match (marker, items.last_mut()) {
                (Some(marker), _) => {
                    base = indent;
                    let number = &marker.text[..marker.text.len() - 1];
                    let gap = if marker.gap > 4 { 1 } else { marker.gap };
                    items.push(Item {
                        ordered: !number.is_empty(),
                        start: number.parse().unwrap_or(1),
                        content_width: indent + marker.text.len() + gap,
                        lines: vec![marker.rest],
                    });
                }
                (None, Some(item)) => item.lines.push(dedent(line, item.content_width)),
                (None, None) => {}
            }
        }
        for mut item in items {
            let task = task_item(item.lines[0]);
            if let Some((_, rest)) = task {
                item.lines[0] = rest;
            }
            let parsed = ListItem {
                task: task.map(|(checked, _)| checked),
                body: self.nested(&item.lines, depth),
            };
            match out.last_mut() {
                Some(Block::List { ordered, items, .. }) if *ordered == item.ordered => {
                    items.push(parsed);
                }
                _ => out.push(Block::List {
                    ordered: item.ordered,
                    start: item.start,
                    items: vec![parsed],
                }),
            }
        }
    }
}

fn task_item(line: &str) -> Option<(bool, &str)> {
    let rest = line.strip_prefix('[')?;
    let checked = match rest.chars().next()? {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let rest = rest[1..].strip_prefix(']')?;
    rest.starts_with(char::is_whitespace)
        .then(|| (checked, rest.trim_start()))
}

pub(super) fn parse_document(input: &str, opts: &MdOptions) -> Vec<Block> {
    if input.is_empty() {
        return Vec::new();
    }
    let text = strip_slot_markers(input).replace("\r\n", "\n").replace('\r', "\n");
    let mut slots = Slots::default();
    let text = extract_fences(&text, &mut slots, opts);
    let mut text = protect_literals(&text, &mut slots);
    if opts.mentions && text.contains('@') {
        text = replace_mentions(&text, opts.bot_names, &mut slots);
    }
    let mut parser = BlockParser {
        slots,
        opts,
        used_ids: HashMap::new(),
    };
    let lines: Vec<&str> = text.split('\n').collect();
    parser.blocks(&lines, 0)
}
