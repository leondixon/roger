use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    fn parse_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_uppercase().as_str() {
            "[!NOTE]" => Some(Self::Note),
            "[!TIP]" => Some(Self::Tip),
            "[!IMPORTANT]" => Some(Self::Important),
            "[!WARNING]" => Some(Self::Warning),
            "[!CAUTION]" => Some(Self::Caution),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    BulletList(Vec<String>),
    CodeBlock { lang: Option<String>, code: String },
    Alert { kind: AlertKind, text: String },
    Divider,
}

pub fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut blocks = Vec::new();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            idx += 1;
            continue;
        }

        if let Some((fence_char, fence_len, lang)) = parse_code_fence(trimmed) {
            idx += 1;
            let mut code_lines = Vec::new();
            while idx < lines.len() {
                let candidate = lines[idx].trim();
                if is_closing_fence(candidate, fence_char, fence_len) {
                    idx += 1;
                    break;
                }
                code_lines.push(lines[idx]);
                idx += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        if is_divider(trimmed) {
            blocks.push(MdBlock::Divider);
            idx += 1;
            continue;
        }

        if let Some((level, text)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading { level, text });
            idx += 1;
            continue;
        }

        if let Some((kind, inline_rest)) = parse_alert_header(trimmed) {
            idx += 1;
            let mut body_lines = Vec::new();
            if !inline_rest.is_empty() {
                body_lines.push(inline_rest.to_string());
            }
            while idx < lines.len() {
                let cur = lines[idx].trim_start();
                if let Some(after_gt) = cur.strip_prefix('>') {
                    let content = after_gt.strip_prefix(' ').unwrap_or(after_gt).trim_end();
                    body_lines.push(content.to_string());
                    idx += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Alert {
                kind,
                text: body_lines.join("\n").trim().to_string(),
            });
            continue;
        }

        if parse_bullet_item(trimmed).is_some() {
            let mut items = Vec::new();
            while idx < lines.len() {
                let cur = lines[idx].trim();
                if let Some(item) = parse_bullet_item(cur) {
                    items.push(item.to_string());
                    idx += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BulletList(items));
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while idx < lines.len() {
                let cur = lines[idx].trim_start();
                if let Some(after_gt) = cur.strip_prefix('>') {
                    let content = after_gt.strip_prefix(' ').unwrap_or(after_gt).trim();
                    if !content.is_empty() {
                        quote_lines.push(content);
                    }
                    idx += 1;
                } else {
                    break;
                }
            }
            if !quote_lines.is_empty() {
                blocks.push(MdBlock::Paragraph(quote_lines.join(" ")));
            }
            continue;
        }

        let mut para_lines = Vec::new();
        while idx < lines.len() {
            let cur = lines[idx].trim();
            if cur.is_empty()
                || parse_code_fence(cur).is_some()
                || is_divider(cur)
                || parse_heading(cur).is_some()
                || parse_alert_header(cur).is_some()
                || parse_bullet_item(cur).is_some()
                || cur.starts_with('>')
            {
                break;
            }
            para_lines.push(cur);
            idx += 1;
        }
        if !para_lines.is_empty() {
            blocks.push(MdBlock::Paragraph(para_lines.join(" ")));
        }
    }

    blocks
}

fn parse_code_fence(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let fence_len = trimmed.chars().take_while(|&c| c == first).count();
    if fence_len < 3 {
        return None;
    }
    let rest = trimmed[fence_len..].trim();
    if first == '`' && rest.contains('`') {
        return None;
    }
    let lang = rest
        .split_whitespace()
        .next()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    Some((first, fence_len, lang))
}

fn is_closing_fence(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_divider(trimmed: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if ch != '-' && ch != '*' && ch != '_' {
            return false;
        }
        if let Some(m) = marker {
            if m != ch {
                return false;
            }
        } else {
            marker = Some(ch);
        }
        count += 1;
    }
    count >= 3
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    Some((hashes as u8, text.to_string()))
}

fn parse_alert_header(trimmed: &str) -> Option<(AlertKind, &str)> {
    let after_gt = trimmed.strip_prefix('>')?.trim_start();
    let end_bracket = after_gt.find(']')?;
    let tag = &after_gt[..=end_bracket];
    let kind = AlertKind::parse_tag(tag)?;
    let rest = after_gt[end_bracket + 1..].trim();
    Some((kind, rest))
}

fn parse_bullet_item(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed.strip_prefix("- ") {
        return Some(rest.trim());
    }
    if let Some(rest) = trimmed.strip_prefix("* ") {
        return Some(rest.trim());
    }
    if let Some(rest) = trimmed.strip_prefix("+ ") {
        return Some(rest.trim());
    }
    None
}
