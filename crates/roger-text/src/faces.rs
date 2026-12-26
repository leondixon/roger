//! Font faces used when the primary face cannot draw a character by itself.
//!
//! ab_glyph stays the fast path for text the primary face covers one glyph per character.
//! Everything else goes through harfrust (HarfBuzz shaping, needed for Arabic joining, Indic
//! reordering, mark placement and emoji sequences) and swash (outline and colour bitmap
//! rasterising). Faces are mapped on first use because the emoji font alone is close to 200 MB.

use memmap2::Mmap;
use roger_core::{FontKind, RasterizedGlyph};
use std::cell::RefCell;
use std::fs::File;
use std::sync::OnceLock;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::text::{Codepoint, Script};
use swash::{CacheKey, FontRef};

pub(crate) const EMOJI: u16 = 4;

const FACE_PATHS: &[&str] = &[
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/SFNSMono.ttf",
    "/System/Library/Fonts/SFNSItalic.ttf",
    "/System/Library/Fonts/SFNSMonoItalic.ttf",
    "/System/Library/Fonts/Apple Color Emoji.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    "/System/Library/Fonts/SFArabic.ttf",
    "/System/Library/Fonts/SFHebrew.ttf",
    "/System/Library/Fonts/ThonburiUI.ttc",
    "/System/Library/Fonts/Kohinoor.ttc",
    "/System/Library/Fonts/KohinoorBangla.ttc",
    "/System/Library/Fonts/KohinoorGujarati.ttc",
    "/System/Library/Fonts/KohinoorTelugu.ttc",
    "/System/Library/Fonts/MuktaMahee.ttc",
    "/System/Library/Fonts/NotoSansKannada.ttc",
    "/System/Library/Fonts/NotoSansOriya.ttc",
    "/System/Library/Fonts/NotoSansMyanmar.ttc",
    "/System/Library/Fonts/SFArmenian.ttf",
    "/System/Library/Fonts/SFGeorgian.ttf",
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/System/Library/Fonts/Menlo.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
];

const FACE_COUNT: usize = FACE_PATHS.len();

static FACES: [OnceLock<Option<Face>>; FACE_COUNT] = [const { OnceLock::new() }; FACE_COUNT];

pub(crate) struct Face {
    data: &'static [u8],
    offset: u32,
    key: CacheKey,
    shaping: harfrust::Font,
    upem: f32,
}

pub(crate) struct ShapedGlyph {
    pub glyph: u16,
    pub cluster: u32,
    pub advance: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Face {
    fn load(path: &str) -> Option<Self> {
        let file = File::open(path).ok()?;
        // SAFETY: these are read-only system fonts on the sealed system volume, so the mapping
        // cannot be truncated or changed while it is alive.
        let map = unsafe { Mmap::map(&file) }.ok()?;
        let data: &'static [u8] = Box::leak(Box::new(map));
        let font = FontRef::from_index(data, 0)?;
        let shaping = harfrust::Font::new(data, 0)?;
        let upem = f32::from(shaping.units_per_em()).max(1.0);
        Some(Self {
            data,
            offset: font.offset,
            key: font.key,
            shaping,
            upem,
        })
    }

    fn font_ref(&self) -> FontRef<'static> {
        FontRef {
            data: self.data,
            offset: self.offset,
            key: self.key,
        }
    }

    fn has(&self, ch: char) -> bool {
        self.font_ref().charmap().map(ch) != 0
    }

    pub(crate) fn shape(&self, text: &str, base: usize, size: f32, rtl: bool) -> Vec<ShapedGlyph> {
        let mut buffer = harfrust::Buffer::new();
        for (i, ch) in text.char_indices() {
            buffer.push(ch as u32, (base + i) as u32);
        }
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            harfrust::Direction::RightToLeft
        } else {
            harfrust::Direction::LeftToRight
        });
        let font = harfrust::ShaperFont::new(&self.shaping);
        harfrust::shape(&font, &mut buffer, harfrust::ShapeOptions::new())
            .expect("direction is set and the buffer holds unshaped text");
        let k = size / self.upem;
        buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| ShapedGlyph {
                glyph: info.glyph_id as u16,
                cluster: info.cluster,
                advance: pos.x_advance as f32 * k,
                dx: pos.x_offset as f32 * k,
                dy: -pos.y_offset as f32 * k,
            })
            .collect()
    }

    pub(crate) fn rasterize(&self, glyph: u16, px_size: u16) -> Option<RasterizedGlyph> {
        thread_local! {
            static SCALER: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
        }
        SCALER.with_borrow_mut(|ctx| {
            let mut scaler = ctx.builder(self.font_ref()).size(f32::from(px_size)).build();
            let image = Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .render(&mut scaler, glyph)?;
            if image.placement.width == 0 || image.placement.height == 0 {
                return None;
            }
            Some(RasterizedGlyph {
                width: image.placement.width,
                height: image.placement.height,
                offset_x: image.placement.left as f32,
                offset_y: -image.placement.top as f32,
                advance: 0.0,
                alpha: image.data,
                is_color: image.content == Content::Color,
            })
        })
    }
}

pub(crate) fn face(id: u16) -> Option<&'static Face> {
    let slot = FACES.get(usize::from(id))?;
    slot.get_or_init(|| Face::load(FACE_PATHS[usize::from(id)]))
        .as_ref()
}

pub(crate) fn primary(font: FontKind, italic: bool) -> u16 {
    match (font, italic) {
        (FontKind::Sans, false) => 0,
        (FontKind::Mono, false) => 1,
        (FontKind::Sans, true) => 2,
        (FontKind::Mono, true) => 3,
    }
}

fn is_joiner(ch: char) -> bool {
    matches!(ch, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{200e}' | '\u{200f}'
        | '\u{2066}'..='\u{2069}' | '\u{202a}'..='\u{202e}')
}

/// Characters drawn as emoji without a variation selector.
fn is_emoji_by_default(ch: char) -> bool {
    match ch as u32 {
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA
        | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755
        | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 => true,
        0x1F000..=0x1FAFF => ch.is_emoji(),
        _ => false,
    }
}

fn is_emoji_cluster(cluster: &str) -> bool {
    if cluster.contains('\u{fe0e}') {
        return false;
    }
    cluster.contains(['\u{fe0f}', '\u{20e3}']) || cluster.chars().next().is_some_and(is_emoji_by_default)
}

pub(crate) fn is_simple_script(ch: char) -> bool {
    matches!(
        ch.script(),
        Script::Latin | Script::Greek | Script::Cyrillic | Script::Common | Script::Unknown
    )
}

/// True when `cluster` is one character the primary face can draw without shaping.
pub(crate) fn is_simple(cluster: &str, primary_has: impl Fn(char) -> bool) -> bool {
    let mut chars = cluster.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return cluster == "\r\n";
    };
    ch.is_ascii()
        || ch == '↵'
        || (is_simple_script(ch) && !is_joiner(ch) && !is_emoji_by_default(ch) && primary_has(ch))
}

/// Picks the first face in the chain that covers the whole cluster.
pub(crate) fn pick(cluster: &str, font: FontKind, italic: bool) -> u16 {
    let covers = |id: u16| {
        face(id).is_some_and(|f| cluster.chars().all(|c| is_joiner(c) || f.has(c)))
    };
    if is_emoji_cluster(cluster) && covers(EMOJI) {
        return EMOJI;
    }
    let first = primary(font, italic);
    if covers(first) {
        return first;
    }
    let upright = primary(font, false);
    if italic && covers(upright) {
        return upright;
    }
    (EMOJI + 1..FACE_COUNT as u16)
        .chain([EMOJI])
        .find(|&id| covers(id))
        .unwrap_or(first)
}
