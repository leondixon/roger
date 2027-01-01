//! why: parsing never touches network or disk; images stay opaque and unsafe links literal.

mod block;
mod inline;
mod links;
mod plain;

pub use block::{close_open_fence, split_carousel_slides, split_streaming_blocks, StreamingBlocks};
pub use links::{parse_file_link_href, parse_markdown_path_ref, parse_relative_file_href, FileLink};
pub use plain::{extract_headings, strip_acp_activity_markers, strip_for_plain_text, Heading};

use crate::AlertKind;
use fancy_regex::{Captures, Regex};
use parking_lot::Mutex;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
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
    DomainChip(String),
    Anchor(String),
    File(FileLink),
    Action { name: String, arg: String },
    Status(String),
    Artifact(String),
    Issue { key: String, href: String },
}

#[derive(Debug, Clone, Copy)]
pub struct IssueLinks<'a> {
    pub url_key: &'a str,
    pub team_keys: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThreadTicket {
    pub key: String,
    pub thread_id: String,
}

pub type ImageKeys<'a> = dyn Fn(&str) -> Option<String> + 'a;

#[derive(Clone, Copy, Default)]
pub struct MdOptions<'a> {
    pub mentions: bool,
    pub bot_names: &'a [String],
    pub image_base_url: Option<&'a str>,
    pub resolve_image: Option<&'a ImageKeys<'a>>,
    pub domain_chips: bool,
    pub issues: Option<IssueLinks<'a>>,
    pub thread_mentions: Option<&'a [ThreadTicket]>,
}

impl MdOptions<'_> {
    fn hash_key(&self, input: &str) -> u64 {
        let mut h = DefaultHasher::new();
        self.mentions.hash(&mut h);
        self.domain_chips.hash(&mut h);
        self.bot_names.hash(&mut h);
        self.image_base_url.hash(&mut h);
        if let Some(issues) = self.issues {
            issues.url_key.hash(&mut h);
            issues.team_keys.hash(&mut h);
        }
        self.thread_mentions.hash(&mut h);
        input.len().hash(&mut h);
        input.hash(&mut h);
        h.finish()
    }

    fn opts_sig(&self) -> String {
        let (url_key, teams) = self
            .issues
            .map_or(("", String::new()), |i| (i.url_key, i.team_keys.join(",")));
        let threads = self.thread_mentions.map(|tickets| {
            let pairs = tickets.iter().map(|t| format!("{}={}", t.key, t.thread_id));
            pairs.collect::<Vec<_>>().join(",")
        });
        format!(
            "{}{}\0{}\0{}\0{url_key}:{teams}\0{threads:?}",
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
const CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;

struct CacheEntry {
    opts_sig: String,
    input: Arc<str>,
    blocks: Arc<Vec<Block>>,
}

#[derive(Default)]
struct ParseCache {
    entries: HashMap<u64, CacheEntry>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl ParseCache {
    fn evict_one(&mut self) {
        if let Some(oldest) = self.order.pop_front() {
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.input.len());
            }
        }
    }

    fn get_or_parse(&mut self, input: &str, opts: &MdOptions) -> Arc<Vec<Block>> {
        let hash = opts.hash_key(input);
        let opts_sig = opts.opts_sig();
        if let Some(hit) = self.entries.get(&hash) {
            if hit.input.as_ref() == input && hit.opts_sig == opts_sig {
                return hit.blocks.clone();
            }
        }
        let blocks = Arc::new(parse(input, opts));
        if input.len() > CACHE_MAX_BYTES / 2 {
            return blocks;
        }
        while self.entries.len() >= CACHE_MAX || self.bytes + input.len() > CACHE_MAX_BYTES {
            if self.order.is_empty() {
                break;
            }
            self.evict_one();
        }
        if let Some(prev) = self.entries.remove(&hash) {
            self.bytes = self.bytes.saturating_sub(prev.input.len());
            self.order.retain(|k| *k != hash);
        }
        let stored: Arc<str> = input.into();
        self.bytes += stored.len();
        self.order.push_back(hash);
        self.entries.insert(
            hash,
            CacheEntry {
                opts_sig,
                input: stored,
                blocks: blocks.clone(),
            },
        );
        blocks
    }
}

static CACHE: LazyLock<Mutex<ParseCache>> = LazyLock::new(Mutex::default);

pub fn clear_cache() {
    let mut cache = CACHE.lock();
    *cache = ParseCache::default();
}

/// why: a custom image resolver bypasses the cache because its answers can change.
pub fn parse_cached(input: &str, opts: &MdOptions) -> Arc<Vec<Block>> {
    if opts.resolve_image.is_some() {
        return Arc::new(parse(input, opts));
    }
    CACHE.lock().get_or_parse(input, opts)
}

/// why: finished blocks come from the cache, so each new token only costs a parse of the last one.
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

pub fn is_tight(body: &[Block]) -> bool {
    body.iter().filter(|b| matches!(b, Block::Paragraph(_))).count() == 1
}
