//! Chat and document Markdown, parsed to a typed tree with the same dialect as the Svelte app.
//!
//! Parsing never touches the network or the disk: image sources come back as opaque strings that
//! a view hands to its image resolver, and unsafe link schemes stay literal text.
//!
//! ```
//! use roger_text::md::{self, Block, Inline, MdOptions};
//! let blocks = md::parse_cached("Hello **world**", &MdOptions::default());
//! assert_eq!(
//!     blocks[0],
//!     Block::Paragraph(vec![
//!         Inline::Text("Hello ".into()),
//!         Inline::Strong(vec![Inline::Text("world".into())]),
//!     ])
//! );
//! ```
//!
//! For text that is still arriving use [`parse_streaming`], which only re-parses the last block.

mod block;
mod inline;
mod links;
mod plain;
#[cfg(test)]
mod cases;
#[cfg(test)]
mod html;
#[cfg(test)]
mod tests;

pub use block::{close_open_fence, split_carousel_slides, split_streaming_blocks, StreamingBlocks};
pub use links::{parse_file_link_href, parse_markdown_path_ref, parse_relative_file_href, FileLink};
pub use plain::{extract_headings, strip_acp_activity_markers, strip_for_plain_text, Heading};

use crate::AlertKind;
use fancy_regex::{Captures, Regex};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// `id` is the anchor slug; nested headings have none.
    Heading {
        level: u8,
        id: Option<String>,
        content: Vec<Inline>,
    },
    Rule,
    Code {
        lang: String,
        code: String,
    },
    Mermaid {
        source: String,
        closed: bool,
    },
    Carousel(Vec<Slide>),
    Table {
        align: Vec<CellAlign>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Quote(Vec<Block>),
    Alert {
        kind: AlertKind,
        body: Vec<Block>,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItem>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// `Some(checked)` for task items.
    pub task: Option<bool>,
    pub body: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Slide {
    Image { src: String, alt: String },
    Blocks(Vec<Block>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Break,
    Code(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strike(Vec<Inline>),
    Link {
        target: LinkTarget,
        content: Vec<Inline>,
    },
    Image {
        src: String,
        alt: String,
    },
    Mention {
        text: String,
        everyone: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    Url(String),
    /// A source citation shown as its domain only.
    DomainChip(String),
    /// Heading id within the same document.
    Anchor(String),
    File(FileLink),
    /// `roger-action:name:arg`.
    Action { name: String, arg: String },
    /// A thread whose live status belongs beside the link.
    Status(String),
    Artifact(String),
    Issue { key: String, href: String },
}

/// The connected Linear workspace; only keys of its teams become ticket links.
#[derive(Debug, Clone, Copy)]
pub struct IssueLinks<'a> {
    pub url_key: &'a str,
    pub team_keys: &'a [String],
}

/// Turns a local image path into the source key given to the image store.
pub type ImageKeys<'a> = dyn Fn(&str) -> Option<String> + 'a;

#[derive(Clone, Copy, Default)]
pub struct MdOptions<'a> {
    pub mentions: bool,
    /// Names with spaces that may follow an `@`.
    pub bot_names: &'a [String],
    pub image_base_url: Option<&'a str>,
    pub resolve_image: Option<&'a ImageKeys<'a>>,
    /// Shows bare URLs and `[1]`-style citations as domain chips.
    pub domain_chips: bool,
    pub issues: Option<IssueLinks<'a>>,
}

impl MdOptions<'_> {
    fn cache_key(&self, input: &str) -> String {
        let (url_key, teams) = self
            .issues
            .map_or(("", String::new()), |i| (i.url_key, i.team_keys.join(",")));
        format!(
            "{}{}\0{}\0{}\0{url_key}:{teams}\0{input}",
            u8::from(self.mentions),
            u8::from(self.domain_chips),
            self.bot_names.join("\u{1}"),
            self.image_base_url.unwrap_or_default(),
        )
    }
}

pub fn parse(input: &str, opts: &MdOptions) -> Vec<Block> {
    block::parse_document(&strip_acp_activity_markers(input), opts)
}

const CACHE_MAX: usize = 512;

#[derive(Default)]
struct ParseCache {
    entries: HashMap<Arc<str>, Arc<Vec<Block>>>,
    order: VecDeque<Arc<str>>,
}

impl ParseCache {
    fn get_or_parse(&mut self, input: &str, opts: &MdOptions) -> Arc<Vec<Block>> {
        let key = opts.cache_key(input);
        if let Some(hit) = self.entries.get(key.as_str()) {
            return hit.clone();
        }
        let blocks = Arc::new(parse(input, opts));
        if self.entries.len() >= CACHE_MAX {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        let key: Arc<str> = key.into();
        self.order.push_back(key.clone());
        self.entries.insert(key, blocks.clone());
        blocks
    }
}

static CACHE: LazyLock<Mutex<ParseCache>> = LazyLock::new(Mutex::default);

/// Cached parse for finished text. A custom image resolver bypasses the cache because its
/// answers can change.
pub fn parse_cached(input: &str, opts: &MdOptions) -> Arc<Vec<Block>> {
    if opts.resolve_image.is_some() {
        return Arc::new(parse(input, opts));
    }
    CACHE.lock().get_or_parse(input, opts)
}

/// Parses text that is still growing. Finished top-level blocks come from the cache, so each new
/// token costs one parse of the last block.
pub fn parse_streaming(input: &str, opts: &MdOptions) -> Vec<Arc<Vec<Block>>> {
    let split = split_streaming_blocks(input);
    let mut out: Vec<_> = split.completed.iter().map(|b| parse_cached(b, opts)).collect();
    if !split.tail.is_empty() {
        out.push(Arc::new(parse(&split.tail, opts)));
    }
    out
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

fn replace_all(re: &Regex, text: &str, f: impl FnMut(&Captures) -> String) -> String {
    // why: a pathological input can exhaust the backtracking limit; showing it unlinked beats
    // failing the whole message.
    re.try_replacen(text, 0, f)
        .map_or_else(|_| text.to_string(), |t| t.into_owned())
}

fn char_before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn char_at(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// Whether a container holds a single paragraph and so needs no paragraph spacing.
pub fn is_tight(body: &[Block]) -> bool {
    body.iter().filter(|b| matches!(b, Block::Paragraph(_))).count() == 1
}
