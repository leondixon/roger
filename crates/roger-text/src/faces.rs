//! why: ab_glyph is the fast path, harfrust and swash the rest; the ~200 MB emoji font maps lazily.

use memmap2::Mmap;
use parking_lot::RwLock;
use roger_core::{FontKind, FontWeight, RasterizedGlyph};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, OnceLock};
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::text::{Codepoint, Script};
use swash::{CacheKey, FontRef, NormalizedCoord};

pub(crate) const EMOJI: u16 = 4;

#[cfg(not(target_os = "linux"))]
pub(crate) const FACE_PATHS: &[&[&str]] = &[
    &[
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ],
    &[
        "/System/Library/Fonts/SFNSMono.ttf",
        "/System/Library/Fonts/Supplemental/Courier New.ttf",
    ],
    &["/System/Library/Fonts/SFNSItalic.ttf"],
    &["/System/Library/Fonts/SFNSMonoItalic.ttf"],
    &["/System/Library/Fonts/Apple Color Emoji.ttc"],
    &["/System/Library/Fonts/Hiragino Sans GB.ttc"],
    &["/System/Library/Fonts/AppleSDGothicNeo.ttc"],
    &["/System/Library/Fonts/SFArabic.ttf"],
    &["/System/Library/Fonts/SFHebrew.ttf"],
    &["/System/Library/Fonts/ThonburiUI.ttc"],
    &["/System/Library/Fonts/Kohinoor.ttc"],
    &["/System/Library/Fonts/KohinoorBangla.ttc"],
    &["/System/Library/Fonts/KohinoorGujarati.ttc"],
    &["/System/Library/Fonts/KohinoorTelugu.ttc"],
    &["/System/Library/Fonts/MuktaMahee.ttc"],
    &["/System/Library/Fonts/NotoSansKannada.ttc"],
    &["/System/Library/Fonts/NotoSansOriya.ttc"],
    &["/System/Library/Fonts/NotoSansMyanmar.ttc"],
    &["/System/Library/Fonts/SFArmenian.ttf"],
    &["/System/Library/Fonts/SFGeorgian.ttf"],
    &["/System/Library/Fonts/Apple Symbols.ttf"],
    &["/System/Library/Fonts/Menlo.ttc"],
    &["/System/Library/Fonts/Supplemental/Arial Unicode.ttf"],
];

#[cfg(target_os = "linux")]
pub(crate) const FACE_PATHS: &[&[&str]] = &[
    &[
        "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ],
    &[
        "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ],
    &[
        "/usr/share/fonts/Adwaita/AdwaitaSans-Italic.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf",
    ],
    &[
        "/usr/share/fonts/Adwaita/AdwaitaMono-Italic.ttf",
        "/usr/share/fonts/liberation/LiberationMono-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Italic.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
    ],
    &[
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansHebrew-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansThai-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansDevanagari-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansBengali-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansGujarati-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansGujarati-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansTelugu-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansTelugu-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansGurmukhi-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansGurmukhi-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansKannada-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansKannada-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansOriya-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansOriya-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansMyanmar-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMyanmar-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansArmenian-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansArmenian-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansGeorgian-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansGeorgian-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/noto/NotoSansMath-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMath-Regular.ttf",
    ],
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
    instances: RwLock<HashMap<(u8, u16), Arc<harfrust::Font>>>,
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
        // SAFETY: these are system fonts only an administrator can write. macOS seals its volume,
        // and Linux package managers replace a font by renaming, which leaves the mapped file intact.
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
        Some(Self {
            data,
            offset: font.offset,
            key: font.key,
            shaping,
            upem,
            has_weight_axis,
            coords,
            instances: RwLock::new(HashMap::new()),
        })
    }

    pub(crate) fn has_weight_axis(&self) -> bool {
        self.has_weight_axis
    }

    fn coords_for(&self, weight: FontWeight) -> &[NormalizedCoord] {
        &self.coords[weight_index(weight)]
    }

    fn instance_for(&self, weight: FontWeight, css_size: f32) -> Arc<harfrust::Font> {
        let w_key = weight_index(weight) as u8;
        let opsz = css_size.clamp(TEXT_OPSZ, 96.0);
        let opsz_key = (opsz * 4.0).round() as u16;
        let key = (w_key, opsz_key);
        if let Some(inst) = self.instances.read().get(&key) {
            return Arc::clone(inst);
        }
        let built = Arc::new(
            self.shaping
                .instance_builder()
                .variations([("wght", weight_value(weight)), ("opsz", f32::from(opsz_key) * 0.25)])
                .build(),
        );
        self.instances.write().insert(key, Arc::clone(&built));
        built
    }

    pub(crate) fn glyph_id(&self, ch: char) -> u16 {
        self.font_ref().charmap().map(ch)
    }

    pub(crate) fn advance(
        &self,
        ch: char,
        weight: FontWeight,
        css_size: f32,
        letter_spacing: f32,
    ) -> Option<f32> {
        let gid = self.glyph_id(ch);
        if gid == 0 {
            return None;
        }
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        self.char_advances(s, weight, css_size, letter_spacing)
            .into_iter()
            .next()
    }

    pub(crate) fn char_advances(
        &self,
        text: &str,
        weight: FontWeight,
        css_size: f32,
        letter_spacing: f32,
    ) -> Vec<f32> {
        let char_count = text.chars().count();
        if char_count == 0 {
            return Vec::new();
        }
        let mut advances = vec![0.0f32; char_count];
        let mut char_by_byte = Vec::with_capacity(char_count);
        for (byte_idx, _) in text.char_indices() {
            char_by_byte.push(byte_idx);
        }
        let inst = if self.has_weight_axis {
            Some(self.instance_for(weight, css_size))
        } else {
            None
        };
        let font = harfrust::ShaperFont::new(inst.as_deref().unwrap_or(&self.shaping));
        let k = css_size / self.upem;
        let space_adv = || {
            let mut sb = harfrust::Buffer::new();
            sb.push(' ' as u32, 0);
            sb.guess_segment_properties();
            sb.set_direction(harfrust::Direction::LeftToRight);
            if harfrust::shape(
                &font,
                &mut sb,
                harfrust::ShapeOptions::new().point_size(Some(css_size)),
            )
            .is_ok()
            {
                let sum: f32 = sb.glyph_positions().iter().map(|p| p.x_advance as f32 * k).sum();
                if sum > 0.0 {
                    return sum;
                }
            }
            css_size * 0.32
        };

        let mut seg_start = 0usize;
        let bytes = text.as_bytes();
        while seg_start < text.len() {
            let mut seg_end = seg_start;
            while seg_end < text.len() {
                let b = bytes[seg_end];
                if b == b'\t' || b == b'\r' {
                    break;
                }
                let Some(ch) = text[seg_end..].chars().next() else {
                    break;
                };
                if ch == '↵' && self.glyph_id('↵') == 0 {
                    break;
                }
                seg_end += ch.len_utf8();
            }
            if seg_end > seg_start {
                let slice = &text[seg_start..seg_end];
                let mut buffer = harfrust::Buffer::new();
                for (rel, ch) in slice.char_indices() {
                    buffer.push(ch as u32, (seg_start + rel) as u32);
                }
                buffer.guess_segment_properties();
                buffer.set_direction(harfrust::Direction::LeftToRight);
                if harfrust::shape(
                    &font,
                    &mut buffer,
                    harfrust::ShapeOptions::new().point_size(Some(css_size)),
                )
                .is_ok()
                {
                    for (info, pos) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
                        let byte_pos = info.cluster as usize;
                        if let Ok(ci) = char_by_byte.binary_search(&byte_pos) {
                            let adv = if info.glyph_id == 0 {
                                space_adv()
                            } else {
                                (pos.x_advance as f32 * k).max(0.0)
                            };
                            advances[ci] += adv;
                        }
                    }
                    if letter_spacing != 0.0 {
                        for (rel, ch) in slice.char_indices() {
                            if ch != '\n' && ch != '\r' {
                                if let Ok(ci) = char_by_byte.binary_search(&(seg_start + rel)) {
                                    if advances[ci] > 0.0 {
                                        advances[ci] = (advances[ci] + letter_spacing).max(0.0);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(ch) = text[seg_end..].chars().next() {
                if let Ok(ci) = char_by_byte.binary_search(&seg_end) {
                    advances[ci] = match ch {
                        '\r' => 0.0,
                        '\t' => space_adv() * 4.0,
                        '↵' => css_size * 0.86,
                        _ => 0.0,
                    };
                }
                seg_start = seg_end + ch.len_utf8();
            } else {
                break;
            }
        }
        advances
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

    pub(crate) fn shape(
        &self,
        text: &str,
        base: usize,
        weight: FontWeight,
        size: f32,
        rtl: bool,
        letter_spacing: f32,
    ) -> Vec<ShapedGlyph> {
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
        let inst = if self.has_weight_axis {
            Some(self.instance_for(weight, size))
        } else {
            None
        };
        let font = harfrust::ShaperFont::new(inst.as_deref().unwrap_or(&self.shaping));
        harfrust::shape(
            &font,
            &mut buffer,
            harfrust::ShapeOptions::new().point_size(Some(size)),
        )
        .expect("direction is set and the buffer holds unshaped text");
        let k = size / self.upem;
        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        infos
            .iter()
            .zip(positions)
            .enumerate()
            .map(|(idx, (info, pos))| {
                let next_same = infos.get(idx + 1).is_some_and(|n| n.cluster == info.cluster);
                let raw = pos.x_advance as f32 * k;
                let advance = if !next_same && raw > 0.0 {
                    (raw + letter_spacing).max(0.0)
                } else {
                    raw
                };
                ShapedGlyph {
                    glyph: info.glyph_id as u16,
                    cluster: info.cluster,
                    advance,
                    dx: pos.x_offset as f32 * k,
                    dy: -pos.y_offset as f32 * k,
                }
            })
            .collect()
    }

    pub(crate) fn rasterize(
        &self,
        glyph: u16,
        weight: FontWeight,
        px_size: f32,
        subpixel_x: f32,
    ) -> Option<RasterizedGlyph> {
        thread_local! {
            static SCALER: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
        }
        let coords = self.coords_for(weight);
        SCALER.with_borrow_mut(|ctx| {
            let mut builder = ctx.builder(self.font_ref()).size(px_size);
            if !coords.is_empty() {
                builder = builder.normalized_coords(coords);
            }
            let mut scaler = builder.build();
            let image = Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .offset(swash::zeno::Vector::new(subpixel_x, 0.0))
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
    slot.get_or_init(|| FACE_PATHS[usize::from(id)].iter().find_map(|path| Face::load(path)))
        .as_ref()
}

pub(crate) fn primary(font: FontKind, italic: bool) -> u16 {
    match (font.is_mono(), italic) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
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
