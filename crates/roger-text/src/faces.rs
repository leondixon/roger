//! why: ab_glyph is the fast path, harfrust and swash the rest; the ~200 MB emoji font maps lazily.

use memmap2::Mmap;
use roger_core::{FontKind, FontWeight, RasterizedGlyph};
use std::cell::RefCell;
use std::fs::File;
use std::sync::OnceLock;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::text::{Codepoint, Script};
use swash::{CacheKey, FontRef, NormalizedCoord};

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

const TEXT_OPSZ: f32 = 17.0;

pub(crate) struct Face {
    data: &'static [u8],
    offset: u32,
    key: CacheKey,
    shaping: harfrust::Font,
    upem: f32,
    has_weight_axis: bool,
    coords: [Vec<NormalizedCoord>; 4],
    trak: Vec<(f32, i16)>,
}

fn weight_index(weight: FontWeight) -> usize {
    match weight {
        FontWeight::Regular => 0,
        FontWeight::Medium => 1,
        FontWeight::SemiBold => 2,
        FontWeight::Bold => 3,
    }
}

fn weight_value(weight: FontWeight) -> f32 {
    match weight {
        FontWeight::Regular => 400.0,
        FontWeight::Medium => 500.0,
        FontWeight::SemiBold => 600.0,
        FontWeight::Bold => 700.0,
    }
}

fn parse_trak_zero(data: &[u8]) -> Vec<(f32, i16)> {
    if data.len() < 12 {
        return Vec::new();
    }
    let num_tables = u16::from_be_bytes([data[4], data[5]]) as usize;
    let mut trak_off = None;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if rec + 16 > data.len() {
            break;
        }
        if &data[rec..rec + 4] == b"trak" {
            let off = u32::from_be_bytes([data[rec + 8], data[rec + 9], data[rec + 10], data[rec + 11]]) as usize;
            let len = u32::from_be_bytes([data[rec + 12], data[rec + 13], data[rec + 14], data[rec + 15]]) as usize;
            if off + len <= data.len() && len >= 12 {
                trak_off = Some((off, len));
            }
            break;
        }
    }
    let Some((off, len)) = trak_off else {
        return Vec::new();
    };
    let table = &data[off..off + len];
    let h_off = u16::from_be_bytes([table[6], table[7]]) as usize;
    if h_off == 0 || h_off + 8 > table.len() {
        return Vec::new();
    }
    let n_tracks = u16::from_be_bytes([table[h_off], table[h_off + 1]]) as usize;
    let n_sizes = u16::from_be_bytes([table[h_off + 2], table[h_off + 3]]) as usize;
    let size_off = u32::from_be_bytes([
        table[h_off + 4],
        table[h_off + 5],
        table[h_off + 6],
        table[h_off + 7],
    ]) as usize;
    if n_sizes == 0 || size_off + n_sizes * 4 > table.len() {
        return Vec::new();
    }
    let mut sizes = Vec::with_capacity(n_sizes);
    for i in 0..n_sizes {
        let p = size_off + i * 4;
        let fixed = i32::from_be_bytes([table[p], table[p + 1], table[p + 2], table[p + 3]]);
        sizes.push(fixed as f32 / 65536.0);
    }
    for k in 0..n_tracks {
        let entry = h_off + 8 + k * 8;
        if entry + 8 > table.len() {
            break;
        }
        let track = i32::from_be_bytes([
            table[entry],
            table[entry + 1],
            table[entry + 2],
            table[entry + 3],
        ]);
        if track == 0 {
            let val_off = u16::from_be_bytes([table[entry + 6], table[entry + 7]]) as usize;
            if val_off + n_sizes * 2 > table.len() {
                return Vec::new();
            }
            return (0..n_sizes)
                .map(|i| {
                    let p = val_off + i * 2;
                    let v = i16::from_be_bytes([table[p], table[p + 1]]);
                    (sizes[i], v)
                })
                .collect();
        }
    }
    Vec::new()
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
        let has_weight_axis = font
            .variations()
            .any(|v| v.tag() == swash::Tag::from_be_bytes(*b"wght"));
        let make_coords = |weight: FontWeight| -> Vec<NormalizedCoord> {
            if !has_weight_axis {
                return Vec::new();
            }
            font.variations()
                .normalized_coords([("wght", weight_value(weight)), ("opsz", TEXT_OPSZ)])
                .collect()
        };
        let coords = [
            make_coords(FontWeight::Regular),
            make_coords(FontWeight::Medium),
            make_coords(FontWeight::SemiBold),
            make_coords(FontWeight::Bold),
        ];
        let trak = parse_trak_zero(data);
        Some(Self {
            data,
            offset: font.offset,
            key: font.key,
            shaping,
            upem,
            has_weight_axis,
            coords,
            trak,
        })
    }

    pub(crate) fn has_weight_axis(&self) -> bool {
        self.has_weight_axis
    }

    fn coords_for(&self, weight: FontWeight) -> &[NormalizedCoord] {
        &self.coords[weight_index(weight)]
    }

    pub(crate) fn trak_px(&self, css_size: f32) -> f32 {
        if self.trak.is_empty() {
            return 0.0;
        }
        let units = if css_size <= self.trak[0].0 {
            f32::from(self.trak[0].1)
        } else if css_size >= self.trak[self.trak.len() - 1].0 {
            f32::from(self.trak[self.trak.len() - 1].1)
        } else {
            let mut val = 0.0;
            for w in self.trak.windows(2) {
                if css_size >= w[0].0 && css_size <= w[1].0 {
                    let span = (w[1].0 - w[0].0).max(0.001);
                    let t = (css_size - w[0].0) / span;
                    val = f32::from(w[0].1) + (f32::from(w[1].1) - f32::from(w[0].1)) * t;
                    break;
                }
            }
            val
        };
        units * css_size / self.upem
    }

    pub(crate) fn glyph_id(&self, ch: char) -> u16 {
        self.font_ref().charmap().map(ch)
    }

    pub(crate) fn advance(&self, ch: char, weight: FontWeight, css_size: f32) -> Option<f32> {
        let gid = self.glyph_id(ch);
        if gid == 0 {
            return None;
        }
        let coords = self.coords_for(weight);
        let adv = self
            .font_ref()
            .glyph_metrics(coords)
            .scale(css_size)
            .advance_width(gid);
        Some((adv + self.trak_px(css_size)).max(0.0))
    }

    pub(crate) fn vertical_metrics(&self, weight: FontWeight, px_size: f32) -> (f32, f32) {
        let m = self.font_ref().metrics(self.coords_for(weight)).scale(px_size);
        (m.ascent, -m.descent)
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

    pub(crate) fn rasterize(
        &self,
        glyph: u16,
        weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph> {
        thread_local! {
            static SCALER: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
        }
        let coords = self.coords_for(weight);
        SCALER.with_borrow_mut(|ctx| {
            let mut builder = ctx.builder(self.font_ref()).size(f32::from(px_size));
            if !coords.is_empty() {
                builder = builder.normalized_coords(coords);
            }
            let mut scaler = builder.build();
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

pub(crate) fn is_simple(cluster: &str, primary_has: impl Fn(char) -> bool) -> bool {
    let mut chars = cluster.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return cluster == "\r\n";
    };
    ch.is_ascii()
        || ch == '↵'
        || (is_simple_script(ch) && !is_joiner(ch) && !is_emoji_by_default(ch) && primary_has(ch))
}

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
