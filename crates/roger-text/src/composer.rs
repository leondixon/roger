use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComposerTokenKind {
    LinearIssue,
    Skill,
    Quote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerToken {
    pub kind: ComposerTokenKind,
    pub raw: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    cursor: usize,
}

impl TextBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn insert_str(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.text.drain(prev_idx..self.cursor);
            self.cursor = prev_idx;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            let next_idx = self.cursor + ch.len_utf8();
            self.text.drain(self.cursor..next_idx);
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = prev_idx;
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn tokens(&self) -> Vec<ComposerToken> {
        scan_composer_tokens(&self.text)
    }
}

pub fn scan_composer_tokens(input: &str) -> Vec<ComposerToken> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let at_line_start = i == 0 || bytes[i - 1] == b'\n';
        let preceded_by_boundary = i == 0
            || bytes[i - 1].is_ascii_whitespace()
            || matches!(bytes[i - 1], b'(' | b'[' | b',' | b';');

        if at_line_start && bytes[i] == b'>' {
            let start = i;
            let end = input[i..]
                .find('\n')
                .map(|rel| i + rel)
                .unwrap_or(bytes.len());
            let trimmed_end = input[start..end].trim_end_matches('\r').len() + start;
            if trimmed_end > start + 1 {
                tokens.push(ComposerToken {
                    kind: ComposerTokenKind::Quote,
                    raw: input[start..trimmed_end].to_string(),
                    start,
                    end: trimmed_end,
                });
                i = end;
                continue;
            }
        }

        if bytes[i] == b'"' {
            if let Some(rel_close) = input[i + 1..].find('"') {
                if rel_close > 0 && !input[i + 1..i + 1 + rel_close].contains('\n') {
                    let start = i;
                    let end = i + 1 + rel_close + 1;
                    tokens.push(ComposerToken {
                        kind: ComposerTokenKind::Quote,
                        raw: input[start..end].to_string(),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }

        if preceded_by_boundary && bytes[i] == b'@' {
            if let Some(end) = match_linear_issue(bytes, i) {
                tokens.push(ComposerToken {
                    kind: ComposerTokenKind::LinearIssue,
                    raw: input[i..end].to_string(),
                    start: i,
                    end,
                });
                i = end;
                continue;
            }
        }

        let preceded_by_ws = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if preceded_by_ws && bytes[i] == b'/' {
            if let Some(end) = match_skill(bytes, i) {
                tokens.push(ComposerToken {
                    kind: ComposerTokenKind::Skill,
                    raw: input[i..end].to_string(),
                    start: i,
                    end,
                });
                i = end;
                continue;
            }
        }

        let step = input[i..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(1);
        i += step;
    }

    tokens
}

fn match_linear_issue(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start + 1;
    if pos >= bytes.len() || !bytes[pos].is_ascii_uppercase() {
        return None;
    }
    while pos < bytes.len() && (bytes[pos].is_ascii_uppercase() || bytes[pos].is_ascii_digit()) {
        pos += 1;
    }
    if pos >= bytes.len() || bytes[pos] != b'-' {
        return None;
    }
    pos += 1;
    let digits_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == digits_start {
        return None;
    }
    if pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'-') {
        return None;
    }
    Some(pos)
}

fn match_skill(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start + 1;
    if pos >= bytes.len() || !bytes[pos].is_ascii_alphabetic() {
        return None;
    }
    while pos < bytes.len()
        && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'-' || bytes[pos] == b'_')
    {
        pos += 1;
    }
    if pos < bytes.len() && bytes[pos] == b'/' {
        return None;
    }
    Some(pos)
}
