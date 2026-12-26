//! Syntax highlighting for code blocks and diffs, for the languages the Svelte app registers.
//!
//! A table-driven lexer rather than full grammars: it colours a whole block in microseconds, so
//! it can run on the frame thread and streaming code never flashes from plain to coloured.
//!
//! ```
//! use roger_text::highlight::{highlight, Language, TokenKind};
//! let lines = highlight("let n = 1; // one", Language::from_fence("rs").unwrap());
//! assert_eq!(lines[0][0].kind, TokenKind::Keyword);
//! assert_eq!(&"let n = 1; // one"[lines[0][2].range.clone()], "// one");
//! ```

mod langs;

use langs::{Mode, Spec};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
    /// Properties, variables and keys.
    Attribute,
    /// Tags, annotations and preprocessor lines.
    Meta,
    Inserted,
    Deleted,
    Hunk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Byte range within its line.
    pub range: Range<usize>,
    pub kind: TokenKind,
}

pub type LineTokens = Vec<Token>;

#[derive(Clone, Copy)]
pub struct Language(&'static Spec);

impl std::fmt::Debug for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Language({})", self.0.name)
    }
}

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl Language {
    pub fn name(self) -> &'static str {
        self.0.name
    }

    fn named(name: &str) -> Option<Self> {
        langs::SPECS.iter().find(|s| s.name == name).map(Self)
    }

    /// Language of a fence tag such as `ts`, `rust` or `c++`.
    pub fn from_fence(tag: &str) -> Option<Self> {
        let tag = tag.to_lowercase();
        let name = match tag.as_str() {
            "html" => "xml",
            "golang" => "go",
            "shell" | "console" => "bash",
            "toml" => "ini",
            "c++" => "cpp",
            "c#" => "csharp",
            "docker" => "dockerfile",
            other => other,
        };
        Self::named(name).or_else(|| Self::from_path(&format!("file.{tag}")))
    }

    pub fn from_path(path: &str) -> Option<Self> {
        let base = path.rsplit('/').next()?.to_lowercase();
        if base == "dockerfile" || base.starts_with("dockerfile.") {
            return Self::named("dockerfile");
        }
        if base == "makefile" || base == "gnumakefile" {
            return Self::named("makefile");
        }
        if base == "cmakelists.txt" {
            return Self::named("cmake");
        }
        let (_, ext) = base.rsplit_once('.')?;
        langs::EXTENSIONS
            .iter()
            .find(|(_, exts)| exts.split(' ').any(|e| e == ext))
            .and_then(|(name, _)| Self::named(name))
    }
}

const MAX_CACHED_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE_LEN: usize = 1200;

#[derive(Default)]
struct Cache {
    entries: HashMap<(&'static str, String), Arc<Vec<LineTokens>>>,
    bytes: usize,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

/// Tokens for each line of `code`, cached per block.
pub fn highlight(code: &str, language: Language) -> Arc<Vec<LineTokens>> {
    let key = (language.0.name, code.to_string());
    let mut cache = CACHE.lock();
    if let Some(hit) = cache.entries.get(&key) {
        return hit.clone();
    }
    let lines = Arc::new(tokenize(code, language));
    if cache.bytes + code.len() > MAX_CACHED_BYTES {
        *cache = Cache::default();
    }
    cache.bytes += code.len();
    cache.entries.insert(key, lines.clone());
    lines
}

/// Tokens for one line out of context, as in a diff hunk.
pub fn highlight_line(line: &str, language: Language) -> LineTokens {
    let trimmed = line.trim_start();
    let continues_comment = trimmed.starts_with("*/")
        || trimmed
            .strip_prefix('*')
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    if continues_comment && language.0.block_comments.iter().any(|(open, _)| *open == "/*") {
        return vec![Token {
            range: 0..line.len(),
            kind: TokenKind::Comment,
        }];
    }
    let language = match language.0.mode {
        Mode::Svelte => Language(svelte_line_spec(trimmed)),
        _ => language,
    };
    tokenize(line, language).pop().unwrap_or_default()
}

fn svelte_line_spec(trimmed: &str) -> &'static Spec {
    let markup = ["<", "{#", "{/", "{:", "{@", "-->"];
    let property = trimmed.split_once(':').is_some_and(|(name, value)| {
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            && value.trim_end().ends_with(';')
    });
    let name = if markup.iter().any(|m| trimmed.starts_with(m)) || trimmed.ends_with("/>") {
        "xml"
    } else if property || (trimmed.starts_with(['.', '#', ':']) && trimmed.ends_with('{')) {
        "css"
    } else {
        "typescript"
    };
    langs::spec(name)
}

fn tokenize(code: &str, language: Language) -> Vec<LineTokens> {
    let mut lexer = Lexer {
        src: code,
        at: 0,
        tokens: Vec::new(),
    };
    lexer.run(language.0, code.len());
    split_lines(code, &lexer.tokens)
}

fn split_lines(code: &str, tokens: &[Token]) -> Vec<LineTokens> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut next = 0;
    for line in code.split('\n') {
        let end = start + line.len();
        let mut out = Vec::new();
        while let Some(token) = tokens.get(next).filter(|t| t.range.start < end) {
            let from = token.range.start.max(start);
            let to = token.range.end.min(end);
            if from < to && line.len() <= MAX_LINE_LEN {
                out.push(Token {
                    range: from - start..to - start,
                    kind: token.kind,
                });
            }
            if token.range.end > end {
                break;
            }
            next += 1;
        }
        lines.push(out);
        start = end + 1;
    }
    lines
}

fn is_ident_start(c: char, spec: &Spec) -> bool {
    c.is_alphabetic() || c == '_' || spec.ident.contains(c)
}

fn is_ident(c: char, spec: &Spec) -> bool {
    is_ident_start(c, spec) || c.is_ascii_digit()
}

fn contains_word(list: &str, word: &str, ignore_case: bool) -> bool {
    list.split_ascii_whitespace()
        .any(|w| w == word || (ignore_case && w.eq_ignore_ascii_case(word)))
}

struct Lexer<'s> {
    src: &'s str,
    at: usize,
    tokens: Vec<Token>,
}

impl<'s> Lexer<'s> {
    fn rest(&self) -> &'s str {
        &self.src[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn line_rest(&self) -> &'s str {
        self.rest().split('\n').next().unwrap_or_default()
    }

    fn token(&mut self, len: usize, kind: TokenKind) {
        if len > 0 {
            self.tokens.push(Token {
                range: self.at..self.at + len,
                kind,
            });
        }
        self.at += len;
    }

    fn span_while(&self, mut f: impl FnMut(char) -> bool) -> usize {
        self.rest().find(|c| !f(c)).unwrap_or(self.rest().len())
    }

    fn at_line_start(&self) -> bool {
        self.src[..self.at]
            .rsplit('\n')
            .next()
            .is_none_or(|l| l.trim().is_empty())
    }

    fn run(&mut self, spec: &'static Spec, end: usize) {
        while self.at < end {
            let before = self.at;
            match spec.mode {
                Mode::Code | Mode::Json => self.code(spec),
                Mode::Markup | Mode::Svelte => self.markup(spec),
                Mode::Css => self.css(spec),
                Mode::Markdown => self.markdown(),
                Mode::Yaml | Mode::Ini => self.keyed_line(spec),
                Mode::Diff => self.diff_line(),
            }
            if self.at == before {
                self.at += self.peek().map_or(1, char::len_utf8);
            }
        }
    }

    fn comment(&mut self, spec: &Spec) -> bool {
        let rest = self.rest();
        for (open, close) in spec.block_comments {
            if let Some(body) = rest.strip_prefix(open) {
                let len = body
                    .find(close)
                    .map_or(rest.len(), |i| open.len() + i + close.len());
                self.token(len, TokenKind::Comment);
                return true;
            }
        }
        let line = spec.line_comments.iter().any(|open| {
            // why: `#` inside `$#`, `foo#bar` or a URL fragment is not a shell comment.
            rest.starts_with(open)
                && (*open != "#"
                    || self.src[..self.at]
                        .chars()
                        .next_back()
                        .is_none_or(char::is_whitespace))
        });
        if line {
            self.token(self.line_rest().len(), TokenKind::Comment);
        }
        line
    }

    /// Length of the string literal at the cursor, or `None` when there is none.
    fn string_len(&self, spec: &Spec) -> Option<usize> {
        let rest = self.rest();
        let rule = spec.strings.iter().find(|r| rest.starts_with(r.open))?;
        let mut at = rule.open.len();
        while at < rest.len() {
            let tail = &rest[at..];
            if tail.starts_with(rule.close) {
                return Some(at + rule.close.len());
            }
            let c = tail.chars().next()?;
            if c == '\n' && !rule.multiline {
                // An apostrophe in prose or a Rust lifetime rather than a string.
                return (rule.open != "'").then_some(at);
            }
            at += c.len_utf8();
            if c == '\\' && rule.escapes {
                at += rest[at..].chars().next().map_or(0, char::len_utf8);
            }
        }
        (rule.open != "'").then_some(rest.len())
    }

    /// Length of a `/pattern/flags` literal, or `None` where a slash means division.
    fn regex_len(&self) -> Option<usize> {
        let before = self.src[..self.at].trim_end();
        let starts_value = before.is_empty()
            || before.ends_with(|c: char| "(,=:[!&|?{};+".contains(c))
            || before.ends_with("return");
        if !starts_value {
            return None;
        }
        let line = self.line_rest();
        let mut in_class = false;
        let mut escaped = false;
        let close = line.char_indices().skip(1).find(|&(_, c)| {
            if escaped {
                escaped = false;
                return false;
            }
            match c {
                '\\' => escaped = true,
                '[' => in_class = true,
                ']' => in_class = false,
                _ => {}
            }
            c == '/' && !in_class
        })?;
        let body = &line[close.0 + 1..];
        let flags = body.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(body.len());
        Some(close.0 + 1 + flags)
    }

    fn number(&mut self) -> bool {
        let rest = self.rest();
        let mut chars = rest.chars();
        let first = chars.next().unwrap_or(' ');
        let starts = first.is_ascii_digit()
            || (first == '.' && chars.next().is_some_and(|c| c.is_ascii_digit()));
        if !starts {
            return false;
        }
        let mut prev = ' ';
        let mut seen_range = false;
        let len = self.span_while(|c| {
            let ok = !seen_range
                && (c.is_ascii_alphanumeric()
                    || c == '_'
                    || c == '.'
                    || ((c == '+' || c == '-') && (prev == 'e' || prev == 'E')));
            seen_range |= c == '.' && prev == '.';
            prev = c;
            ok
        });
        let len = if rest[..len].ends_with("..") {
            len - 2
        } else {
            len
        };
        self.token(len, TokenKind::Number);
        true
    }

    fn code(&mut self, spec: &'static Spec) {
        let Some(c) = self.peek() else { return };
        if c.is_whitespace() {
            self.at += c.len_utf8();
            return;
        }
        if self.comment(spec) {
            return;
        }
        let rest = self.rest();
        if spec.preprocessor && c == '#' && self.at_line_start() {
            self.token(self.line_rest().len(), TokenKind::Meta);
            return;
        }
        if c == '#' && rest.starts_with("#[") || rest.starts_with("#![") {
            let len = self.line_rest().find(']').map_or(1, |i| i + 1);
            self.token(len, TokenKind::Meta);
            return;
        }
        if spec.name == "rust" && c == '\'' {
            self.rust_quote();
            return;
        }
        if let Some(len) = self.string_len(spec) {
            let is_key = spec.mode == Mode::Json && rest[len..].trim_start().starts_with(':');
            let kind = if is_key { TokenKind::Attribute } else { TokenKind::String };
            self.token(len, kind);
            return;
        }
        if c == '/' && spec.regex_literals {
            if let Some(len) = self.regex_len() {
                self.token(len, TokenKind::String);
                return;
            }
        }
        if self.number() {
            return;
        }
        if c == '@' && spec.annotations {
            let len = 1 + self.src[self.at + 1..]
                .find(|c: char| !(is_ident(c, spec) || c == '.'))
                .unwrap_or(rest.len() - 1);
            self.token(len, TokenKind::Meta);
            return;
        }
        if c == '$' && spec.sigil_variables {
            let braced = rest.starts_with("${");
            let len = if braced {
                self.line_rest().find('}').map_or(2, |i| i + 1)
            } else {
                1 + rest[1..]
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len() - 1)
            };
            self.token(len, TokenKind::Attribute);
            return;
        }
        if !is_ident_start(c, spec) {
            self.at += c.len_utf8();
            return;
        }
        self.word(spec);
    }

    fn rust_quote(&mut self) {
        let rest = self.rest();
        let mut chars = rest.char_indices().skip(1);
        let close = match chars.next() {
            Some((_, '\\')) => rest[2..].char_indices().skip(1).find(|(_, c)| *c == '\'').map(|(i, _)| i + 3),
            Some((i, c)) => {
                let end = i + c.len_utf8();
                rest[end..].starts_with('\'').then_some(end + 1)
            }
            None => None,
        };
        match close {
            Some(len) => self.token(len, TokenKind::String),
            None => {
                let len = 1 + rest[1..]
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len() - 1);
                self.token(len, TokenKind::Meta);
            }
        }
    }

    fn word(&mut self, spec: &'static Spec) {
        let len = self.span_while(|c| is_ident(c, spec));
        let word = &self.rest()[..len];
        let after = &self.rest()[len..];
        let before = self.src[..self.at].trim_end_matches([' ', '\t']);
        let is_member = before.ends_with('.') && !before.ends_with("..");
        let macro_call = spec.name == "rust" && after.starts_with('!') && !after.starts_with("!=");
        let called = after.starts_with('(')
            || (spec.name == "rust" && after.starts_with("::<"))
            || macro_call
            || ["fn", "func", "fun", "def", "function"]
                .iter()
                .any(|k| before.ends_with(k) && contains_word(spec.keywords, k, false));
        let is_type = (!is_member && contains_word(spec.types, word, spec.ignore_case))
            || (spec.capital_types
                && word.starts_with(|c: char| c.is_uppercase())
                && (word.len() == 1 || word.contains(|c: char| c.is_lowercase())));
        let kind = if !is_member && contains_word(spec.keywords, word, spec.ignore_case) {
            Some(TokenKind::Keyword)
        } else if is_type {
            Some(TokenKind::Type)
        } else if called || (spec.command_words && self.starts_command(before)) {
            Some(TokenKind::Function)
        } else if is_member || self.is_object_key(spec, before, after) {
            Some(TokenKind::Attribute)
        } else {
            None
        };
        match kind {
            Some(kind) => self.token(len + usize::from(macro_call), kind),
            None => self.at += len,
        }
    }

    fn starts_command(&self, before: &str) -> bool {
        before.is_empty() || before.ends_with(['\n', '|', ';', '&', '(', '`'])
    }

    fn is_object_key(&self, spec: &Spec, before: &str, after: &str) -> bool {
        spec.capital_types
            && after.trim_start_matches('?').starts_with(':')
            && !after.starts_with("::")
            && before.trim_end().ends_with(['{', ',', '(', ';'])
    }

    fn until(&self, end: &str) -> usize {
        self.rest().find(end).map_or(self.src.len(), |i| self.at + i)
    }

    fn markup(&mut self, spec: &'static Spec) {
        let rest = self.rest();
        if self.comment(spec) {
            return;
        }
        if spec.mode == Mode::Svelte && rest.starts_with('{') {
            self.braced_expression();
            return;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            let len = rest.find('>').map_or(rest.len(), |i| i + 1);
            self.token(len, TokenKind::Meta);
            return;
        }
        let name_at = if rest.starts_with("</") { 2 } else { 1 };
        let is_tag = rest.starts_with('<')
            && rest[name_at.min(rest.len())..].starts_with(|c: char| c.is_alphabetic());
        if !is_tag {
            let first = self.peek().map_or(0, char::len_utf8);
            self.at += rest[first..]
                .find(['<', '{'])
                .map_or(rest.len(), |i| i + first);
            return;
        }
        let name_len = rest[name_at..]
            .find(|c: char| !(c.is_alphanumeric() || "-:._".contains(c)))
            .unwrap_or(rest.len() - name_at);
        let name = &rest[name_at..name_at + name_len];
        self.token(name_at + name_len, TokenKind::Meta);
        self.attributes(spec);
        if name_at == 1 && (name == "script" || name == "style") {
            let end = self.until(if name == "script" { "</script" } else { "</style" });
            self.run(langs::spec(if name == "script" { "typescript" } else { "scss" }), end);
            self.at = end;
        }
    }

    fn attributes(&mut self, spec: &'static Spec) {
        while let Some(c) = self.peek() {
            match c {
                '>' => {
                    self.token(1, TokenKind::Meta);
                    return;
                }
                '/' if self.rest().starts_with("/>") => {
                    self.token(2, TokenKind::Meta);
                    return;
                }
                '"' | '\'' => {
                    let len = self.rest()[1..].find(c).map_or(self.rest().len(), |i| i + 2);
                    self.token(len, TokenKind::String);
                }
                '{' if spec.mode == Mode::Svelte => self.braced_expression(),
                c if c.is_alphabetic() || "@:_".contains(c) => {
                    let len = self.span_while(|c| c.is_alphanumeric() || "-:._@|".contains(c));
                    self.token(len, TokenKind::Attribute);
                }
                c => self.at += c.len_utf8(),
            }
        }
    }

    fn braced_expression(&mut self) {
        let mut depth = 0usize;
        let len = self
            .rest()
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(self.rest().len(), |(i, _)| i + 1);
        let end = self.at + len;
        let block = self.rest()[1..].starts_with(['#', '/', ':', '@']);
        if block {
            let word = 2 + self.rest()[2..]
                .find(|c: char| !c.is_alphabetic())
                .unwrap_or(self.rest().len() - 2);
            self.token(word.min(len), TokenKind::Keyword);
        }
        self.run(langs::spec("typescript"), end);
        self.at = end;
    }

    fn css(&mut self, spec: &'static Spec) {
        let Some(c) = self.peek() else { return };
        if self.comment(spec) {
            return;
        }
        if let Some(len) = self.string_len(spec) {
            self.token(len, TokenKind::String);
            return;
        }
        let rest = self.rest();
        let ident = |s: &str| s.find(|c: char| !(c.is_alphanumeric() || "-_".contains(c))).unwrap_or(s.len());
        if c == '@' {
            self.token(1 + ident(&rest[1..]), TokenKind::Keyword);
            return;
        }
        if c == '$' || rest.starts_with("--") {
            self.token(1 + ident(&rest[1..]), TokenKind::Attribute);
            return;
        }
        let in_value = {
            let line = self.src[..self.at].rsplit(['{', ';', '}', '\n']).next().unwrap_or_default();
            line.contains(':')
        };
        if c == '#' && in_value {
            self.token(1 + ident(&rest[1..]), TokenKind::Number);
            return;
        }
        if (c == '.' || c == '#' || c == '&' || c == ':') && !in_value {
            let len = 1 + ident(&rest[1..]);
            self.token(len, TokenKind::Type);
            return;
        }
        if self.number() {
            if self.peek() == Some('%') {
                self.token(1, TokenKind::Number);
            }
            return;
        }
        if !(c.is_alphabetic() || c == '-') {
            self.at += c.len_utf8();
            return;
        }
        let len = ident(rest).max(1);
        let after = rest[len..].trim_start();
        let is_property = !in_value
            && after.starts_with(':')
            && !after.split(['\n', ';']).next().unwrap_or_default().contains('{');
        if is_property {
            self.token(len, TokenKind::Attribute);
        } else if rest[len..].starts_with('(') {
            self.token(len, TokenKind::Function);
        } else if in_value {
            self.at += len;
        } else {
            self.token(len, TokenKind::Keyword);
        }
    }

    fn markdown(&mut self) {
        let line = self.line_rest();
        let body = line.trim_start();
        let indent = line.len() - body.len();
        if self.at_line_start() && !body.is_empty() {
            if body.starts_with("```") || body.starts_with("~~~") {
                let fence = &body[..3];
                let open = self.at + line.len();
                let close = self.src[open..]
                    .find(&format!("\n{fence}"))
                    .map_or(self.src.len(), |i| open + i + 1);
                let end = close + self.src[close..].split('\n').next().unwrap_or_default().len();
                self.token(end - self.at, TokenKind::String);
                return;
            }
            if body.starts_with('#') || body.starts_with('>') {
                let kind = if body.starts_with('#') {
                    TokenKind::Keyword
                } else {
                    TokenKind::Comment
                };
                self.token(line.len(), kind);
                return;
            }
            let digits = body.bytes().take_while(u8::is_ascii_digit).count();
            let marker = &body[digits..];
            let is_bullet = (digits > 0 && marker.starts_with(". "))
                || (digits == 0 && ["- ", "* ", "+ "].iter().any(|m| marker.starts_with(m)));
            if is_bullet {
                self.at += indent;
                self.token(digits + 1, TokenKind::Number);
                return;
            }
        }
        for (open, close, kind) in [
            ("`", "`", TokenKind::String),
            ("**", "**", TokenKind::Type),
            ("](", ")", TokenKind::String),
        ] {
            if let Some(after) = line.strip_prefix(open) {
                if let Some(end) = after.find(close) {
                    self.token(open.len() + end + close.len(), kind);
                    return;
                }
            }
        }
        let first = self.peek().map_or(0, char::len_utf8);
        self.at += line
            .get(first..)
            .and_then(|l| l.find(['`', '*', ']']))
            .map_or(line.len().max(first), |i| i + first);
    }

    /// One line of `key: value` or `key = value`.
    fn keyed_line(&mut self, spec: &'static Spec) {
        if self.at_line_start() {
            let line = self.line_rest();
            let body = line.trim_start();
            self.at += line.len() - body.len();
            if spec.mode == Mode::Ini && body.starts_with('[') {
                let len = body.find('#').map_or(body.len(), |i| body[..i].trim_end().len());
                self.token(len, TokenKind::Keyword);
                return;
            }
            let dashes = body.len() - body.trim_start_matches(['-', ' ']).len();
            if spec.mode == Mode::Yaml && body.starts_with("- ") {
                self.token(1, TokenKind::Number);
                self.at += dashes - 1;
            }
            let body = self.line_rest();
            let separator = if spec.mode == Mode::Yaml { ':' } else { '=' };
            let key = body.find(separator).filter(|&i| {
                let after = &body[i + 1..];
                spec.mode == Mode::Ini || after.is_empty() || after.starts_with(' ')
            });
            if let Some(key) = key.filter(|_| !body.starts_with(['#', ';'])) {
                self.token(body[..key].trim_end().len(), TokenKind::Attribute);
                self.at = self.src.len() - self.rest().trim_start_matches(' ').len() + 1;
                return;
            }
        }
        self.code(spec);
    }

    fn diff_line(&mut self) {
        let line = self.line_rest();
        let kind = if line.starts_with("+++") || line.starts_with("---") {
            None
        } else if line.starts_with('+') {
            Some(TokenKind::Inserted)
        } else if line.starts_with('-') {
            Some(TokenKind::Deleted)
        } else if line.starts_with("@@") {
            Some(TokenKind::Hunk)
        } else {
            None
        };
        match kind {
            Some(kind) => self.token(line.len(), kind),
            None => self.at += line.len(),
        }
        self.at = (self.at + 1).min(self.src.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(code: &str, lang: &str) -> Vec<(String, TokenKind)> {
        let language = Language::from_fence(lang).unwrap_or_else(|| panic!("no language {lang}"));
        let lines = tokenize(code, language);
        code.split('\n')
            .zip(lines)
            .flat_map(|(line, tokens)| {
                tokens
                    .into_iter()
                    .map(|t| (line[t.range].to_string(), t.kind))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn assert_kinds(code: &str, lang: &str, expected: &[(&str, TokenKind)]) {
        let got = kinds(code, lang);
        for (text, kind) in expected {
            assert!(
                got.iter().any(|(t, k)| t == text && k == kind),
                "{lang}: want {text:?} as {kind:?} in {got:?}"
            );
        }
    }

    #[test]
    fn colours_common_languages() {
        use TokenKind::*;
        assert_kinds(
            "#[derive(Debug)]\nfn main<'a>(x: &'a str) -> Vec<u8> { let c = 'x'; println!(\"{x}\"); 0..10 } /* a\nb */",
            "rust",
            &[
                ("#[derive(Debug)]", Meta),
                ("fn", Keyword),
                ("main", Function),
                ("'a", Meta),
                ("Vec", Type),
                ("u8", Type),
                ("'x'", String),
                ("println!", Function),
                ("\"{x}\"", String),
                ("0", Number),
                ("b */", Comment),
            ],
        );
        assert_kinds(
            "x = /[/\"]+/g; export const f = async (a: Foo) => `x\n${a}`; // hi\nobj.prop = null; call(1.5e-3)",
            "ts",
            &[
                ("/[/\"]+/g", String),
                ("export", Keyword),
                ("Foo", Type),
                ("${a}`", String),
                ("// hi", Comment),
                ("prop", Attribute),
                ("null", Keyword),
                ("call", Function),
                ("1.5e-3", Number),
            ],
        );
        assert_kinds(
            "@cached\ndef f(self):\n    \"\"\"doc\n    more\"\"\"\n    return None # x",
            "py",
            &[
                ("@cached", Meta),
                ("def", Keyword),
                ("f", Function),
                ("    more\"\"\"", String),
                ("None", Keyword),
                ("# x", Comment),
            ],
        );
        assert_kinds(
            "SELECT id FROM t WHERE name = 'x' -- c",
            "sql",
            &[("SELECT", Keyword), ("'x'", String), ("-- c", Comment)],
        );
        assert_kinds(
            "for f in *.rs; do echo \"$f\" ${HOME}; done # c",
            "bash",
            &[("for", Keyword), ("echo", Type), ("\"$f\"", String), ("${HOME}", Attribute), ("# c", Comment)],
        );
    }

    #[test]
    fn colours_markup_and_data_languages() {
        use TokenKind::*;
        assert_kinds(
            "<!-- c -->\n<script lang=\"ts\">\n  let n = 1;\n</script>\n{#if n > 1}<p class=\"a\" onclick={() => go(n)}>x</p>{/if}\n<style>.a { color: #fff; }</style>",
            "svelte",
            &[
                ("<!-- c -->", Comment),
                ("<script", Meta),
                ("\"ts\"", String),
                ("let", Keyword),
                ("{#if", Keyword),
                ("class", Attribute),
                ("go", Function),
                (".a", Type),
                ("color", Attribute),
                ("#fff", Number),
            ],
        );
        assert_kinds(
            "{\"a\": \"b\", \"n\": [1, true]}",
            "json",
            &[("\"a\"", Attribute), ("\"b\"", String), ("1", Number), ("true", Keyword)],
        );
        assert_kinds(
            "name: ci # c\non:\n  - push\n  - key: \"v\"",
            "yaml",
            &[("name", Attribute), ("# c", Comment), ("on", Attribute), ("-", Number), ("key", Attribute), ("\"v\"", String)],
        );
        assert_kinds(
            "[package]\nname = \"x\"\nok = true",
            "toml",
            &[("[package]", Keyword), ("name", Attribute), ("\"x\"", String), ("true", Keyword)],
        );
        assert_kinds(
            "# Title\n\n- a `b` **c**\n```\nx\n```\ndone",
            "md",
            &[("# Title", Keyword), ("-", Number), ("`b`", String), ("**c**", Type), ("x", String)],
        );
        assert_kinds(
            "@@ -1 +1 @@\n-a\n+b\n c",
            "diff",
            &[("@@ -1 +1 @@", Hunk), ("-a", Deleted), ("+b", Inserted)],
        );
    }

    #[test]
    fn every_registered_language_covers_any_input_without_overlap() {
        let nasty = "é'\"`{<# $ ${ @ /* \\\n<a b='c' {d}>\n---\n[x\n- : =\n```\n0x1F..2 'a \u{1F600}";
        for spec in langs::SPECS {
            for code in [nasty, "", "\n\n", "'", "\"\\", "{", "<", "<a", "</", "#[", "@", "${", "-"] {
                let lines = tokenize(code, Language(spec));
                assert_eq!(lines.len(), code.split('\n').count(), "{}", spec.name);
                for (line, tokens) in code.split('\n').zip(&lines) {
                    let mut last = 0;
                    for t in tokens {
                        assert!(t.range.start >= last && t.range.end <= line.len());
                        assert!(line.get(t.range.clone()).is_some());
                        last = t.range.end;
                    }
                }
            }
        }
    }

    #[test]
    fn resolves_languages_from_fences_and_paths() {
        for (tag, name) in [
            ("TSX", "typescript"),
            ("html", "xml"),
            ("c++", "cpp"),
            ("sh", "bash"),
            ("console", "bash"),
            ("toml", "ini"),
            ("yml", "yaml"),
        ] {
            assert_eq!(Language::from_fence(tag).map(Language::name), Some(name));
        }
        assert_eq!(Language::from_fence(""), None);
        assert_eq!(Language::from_fence("mystery"), None);
        for (path, name) in [
            ("a/Dockerfile.dev", "dockerfile"),
            ("CMakeLists.txt", "cmake"),
            ("x/y.svelte", "svelte"),
            ("b.gradle", "groovy"),
        ] {
            assert_eq!(Language::from_path(path).map(Language::name), Some(name));
        }
        for (name, _) in langs::EXTENSIONS {
            assert!(Language::named(name).is_some(), "{name}");
        }
    }

    #[test]
    fn diff_lines_keep_comment_continuations_and_svelte_sections() {
        let rust = Language::from_fence("rust").unwrap();
        assert_eq!(highlight_line(" * more words", rust)[0].kind, TokenKind::Comment);
        let svelte = Language::from_fence("svelte").unwrap();
        let kind = |line| highlight_line(line, svelte)[0].kind;
        assert_eq!(kind("  color: red;"), TokenKind::Attribute);
        assert_eq!(kind("const a = 1;"), TokenKind::Keyword);
        assert_eq!(kind("<div>"), TokenKind::Meta);
    }
}
