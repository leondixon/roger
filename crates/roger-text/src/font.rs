use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont};
use parking_lot::RwLock;
use crate::faces;
use crate::rich::RichCache;
use roger_core::{
    FaceGlyph, FontKind, FontWeight, GlyphRasterizer, PositionedGlyph, RasterizedGlyph, Rect,
    RichLayout, RichText, TextAlign, TextMeasurer, TextMetrics, TextSpan, TextStyle,
};
use std::collections::HashMap;
use std::fs;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct FxHasher(u64);

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.write_u64(u64::from_ne_bytes(chunk));
        }
        for &b in rem {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_u16(&mut self, i: u16) {
        self.write_u64(u64::from(i));
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

const SANS_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
];

const MONO_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/SFNSMono.ttf",
    "/System/Library/Fonts/Supplemental/Courier New.ttf",
];

pub(crate) const MAX_TEXT_CACHE_ENTRIES: usize = 2048;

type GlyphCacheKey = (char, FontKind, FontWeight, u16);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MeasureKey {
    text_hash: u64,
    text_len: usize,
    font: FontKind,
    weight: FontWeight,
    size_bits: u32,
    line_height_bits: u32,
    wrap: bool,
    max_width_bits: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct LayoutKey {
    text_hash: u64,
    text_len: usize,
    font: FontKind,
    weight: FontWeight,
    size_bits: u32,
    line_height_bits: u32,
    align: u8,
    wrap: bool,
    width_bits: u32,
    height_bits: u32,
    scale_bits: u32,
}

struct GenCache<K, V> {
    cur: FxMap<K, V>,
    prev: FxMap<K, V>,
}

impl<K, V> Default for GenCache<K, V> {
    fn default() -> Self {
        Self {
            cur: FxMap::default(),
            prev: FxMap::default(),
        }
    }
}

impl<K: Eq + std::hash::Hash, V> GenCache<K, V> {
    fn get(&self, key: &K) -> Option<&V> {
        self.cur.get(key).or_else(|| self.prev.get(key))
    }

    fn insert(&mut self, key: K, value: V) {
        if self.cur.len() >= MAX_TEXT_CACHE_ENTRIES && !self.cur.contains_key(&key) {
            self.prev = std::mem::take(&mut self.cur);
        }
        self.cur.insert(key, value);
    }

    fn clear(&mut self) {
        self.cur.clear();
        self.prev.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.cur.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.cur.is_empty() && self.prev.is_empty()
    }
}

pub struct FontEngine {
    sans: Option<FontVec>,
    mono: Option<FontVec>,
    cache: RwLock<FxMap<GlyphCacheKey, Option<RasterizedGlyph>>>,
    measure_cache: RwLock<GenCache<MeasureKey, (String, TextMetrics)>>,
    layout_cache: RwLock<GenCache<LayoutKey, (String, Vec<PositionedGlyph>)>>,
    pub(crate) rich_cache: RwLock<RichCache>,
}

impl Default for FontEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FontEngine {
    pub fn new() -> Self {
        let sans = load_first_font(SANS_CANDIDATES);
        let mono = load_first_font(MONO_CANDIDATES);
        Self {
            sans,
            mono,
            cache: RwLock::new(FxMap::default()),
            measure_cache: RwLock::default(),
            layout_cache: RwLock::default(),
            rich_cache: RwLock::default(),
        }
    }

    pub fn fallback_only() -> Self {
        Self {
            sans: None,
            mono: None,
            cache: RwLock::new(FxMap::default()),
            measure_cache: RwLock::default(),
            layout_cache: RwLock::default(),
            rich_cache: RwLock::default(),
        }
    }

    pub fn has_sans_font(&self) -> bool {
        self.sans.is_some()
    }

    pub fn has_mono_font(&self) -> bool {
        self.mono.is_some()
    }

    pub fn clear_cache(&self) {
        self.cache.write().clear();
        self.measure_cache.write().clear();
        self.layout_cache.write().clear();
        self.rich_cache.write().clear();
    }

    fn font_for(&self, kind: FontKind) -> Option<&FontVec> {
        if kind.is_mono() {
            self.mono.as_ref().or(self.sans.as_ref())
        } else {
            self.sans.as_ref().or(self.mono.as_ref())
        }
    }

    pub(crate) fn primary_face(&self, kind: FontKind) -> Option<&'static faces::Face> {
        self.font_for(kind)?;
        faces::face(faces::primary(kind, false)).filter(|f| f.has_weight_axis())
    }

    pub(crate) fn baseline_in_line(&self, font_kind: FontKind, size: f32, line_h: f32) -> f32 {
        let (raw_asc, raw_desc) = self.vertical_metrics(font_kind, size);
        let asc = raw_asc.round();
        let desc = (-raw_desc).round();
        let half_leading = ((line_h - (asc + desc)) * 0.5).floor();
        half_leading + asc
    }

    pub(crate) fn primary_has(&self, kind: FontKind, ch: char) -> bool {
        self.font_for(kind)
            .is_some_and(|font| font.glyph_id(ch) != GlyphId(0))
    }

    fn rich_from_plain(text: &str, style: &TextStyle) -> RichText {
        RichText::new(style, vec![TextSpan::new(text, style)])
    }

    pub fn shaped_caret_offsets(&self, text: &str, style: &TextStyle) -> Option<Vec<f32>> {
        if self.is_simple_text(text, style.font) {
            return None;
        }
        let unwrapped = TextStyle {
            wrap: false,
            align: TextAlign::Left,
            ..style.clone()
        };
        let layout = self.rich_layout(&Self::rich_from_plain(text, &unwrapped), None);
        let clusters = &layout.lines[0].clusters;
        let edge = |byte: usize| {
            clusters
                .iter()
                .find(|c| c.range.contains(&byte))
                .map(|c| if c.rtl { c.x + c.width } else { c.x })
        };
        let end = clusters
            .iter()
            .max_by_key(|c| c.range.end)
            .map_or(0.0, |c| if c.rtl { c.x } else { c.x + c.width });
        let mut offsets: Vec<f32> = text
            .char_indices()
            .map(|(i, _)| edge(i).unwrap_or(end))
            .collect();
        offsets.push(end);
        Some(offsets)
    }

    fn css_px_scale(font: &FontVec, px_size: f32) -> PxScale {
        let upem = font.units_per_em().unwrap_or(1000.0).max(1.0);
        PxScale::from(px_size * font.height_unscaled() / upem)
    }

    fn extra_weight_advance(weight: FontWeight) -> f32 {
        match weight {
            FontWeight::Regular | FontWeight::Medium => 0.0,
            FontWeight::SemiBold => 0.25,
            FontWeight::Bold => 0.5,
        }
    }

    pub(crate) fn measure_char_step(
        &self,
        ch: char,
        prev: Option<char>,
        font_kind: FontKind,
        weight: FontWeight,
        px_size: f32,
        inv_scale: f32,
    ) -> f32 {
        let weight_bump = Self::extra_weight_advance(weight);
        if ch == '\t' {
            let space_adv =
                self.measure_char_step(' ', None, font_kind, weight, px_size, inv_scale);
            return space_adv * 4.0;
        }
        if let Some(face) = self.primary_face(font_kind) {
            let css_size = px_size * inv_scale;
            let ls = font_kind.letter_spacing();
            if let Some(adv) = face.advance(ch, weight, css_size, ls) {
                return adv;
            }
            if ch == '↵' {
                return css_size * 0.86;
            }
            return face
                .advance(' ', weight, css_size, ls)
                .unwrap_or(css_size * 0.5);
        }
        if let Some(font) = self.font_for(font_kind) {
            let scaled = font.as_scaled(Self::css_px_scale(font, px_size));
            let gid = font.glyph_id(ch);
            if gid == GlyphId(0) && ch == '↵' {
                return px_size * inv_scale * 0.86 + weight_bump;
            }
            let kern = prev
                .map(|p| scaled.kern(font.glyph_id(p), gid))
                .unwrap_or(0.0);
            let adv = scaled.h_advance(gid);
            let extra = if ch.is_whitespace() { 0.0 } else { weight_bump };
            return ((kern + adv) * inv_scale + extra).max(0.0);
        }
        fallback_advance(ch, font_kind, px_size) * inv_scale
            + if ch.is_whitespace() { 0.0 } else { weight_bump }
    }

    fn measure_run_width(
        &self,
        text: &str,
        font_kind: FontKind,
        weight: FontWeight,
        px_size: f32,
        inv_scale: f32,
    ) -> f32 {
        if let Some(face) = self.primary_face(font_kind) {
            return face
                .char_advances(text, weight, px_size * inv_scale, font_kind.letter_spacing())
                .into_iter()
                .sum();
        }
        let mut width = 0.0f32;
        let mut prev: Option<char> = None;
        for ch in text.chars() {
            if ch == '\r' {
                continue;
            }
            width += self.measure_char_step(ch, prev, font_kind, weight, px_size, inv_scale);
            prev = Some(ch);
        }
        width
    }

    fn wrap_lines(
        &self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        px_size: f32,
        inv_scale: f32,
    ) -> Vec<(String, f32)> {
        if text.is_empty() {
            return Vec::new();
        }
        let wrap_limit = if style.wrap {
            max_width.filter(|&w| w > 0.0)
        } else {
            None
        };

        let mut out = Vec::new();
        for raw_line in text.split('\n') {
            let clean_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let Some(limit) = wrap_limit else {
                let w = self.measure_run_width(
                    clean_line,
                    style.font,
                    style.weight,
                    px_size,
                    inv_scale,
                );
                out.push((clean_line.to_string(), w));
                continue;
            };

            if clean_line.is_empty() {
                out.push((String::new(), 0.0));
                continue;
            }

            let tokens = tokenize_for_wrap(clean_line);
            let mut current = String::new();
            let mut current_w = 0.0f32;

            for token in tokens {
                let is_space = token.chars().all(|c| c == ' ' || c == '\t');
                let token_w = self.measure_run_width(
                    token,
                    style.font,
                    style.weight,
                    px_size,
                    inv_scale,
                );

                if current.is_empty() {
                    if token_w <= limit + 0.01 || is_space {
                        current.push_str(token);
                        current_w = token_w;
                    } else {
                        self.push_broken_word(
                            token,
                            style,
                            limit,
                            px_size,
                            inv_scale,
                            &mut out,
                            &mut current,
                            &mut current_w,
                        );
                    }
                    continue;
                }

                let candidate_w = current_w + token_w;
                if candidate_w <= limit + 0.01 {
                    current.push_str(token);
                    current_w = candidate_w;
                } else if is_space {
                    let trimmed = current.trim_end_matches([' ', '\t']).to_string();
                    let tw = self.measure_run_width(
                        &trimmed,
                        style.font,
                        style.weight,
                        px_size,
                        inv_scale,
                    );
                    out.push((trimmed, tw));
                    current.clear();
                    current_w = 0.0;
                } else {
                    let trimmed = current.trim_end_matches([' ', '\t']).to_string();
                    let tw = self.measure_run_width(
                        &trimmed,
                        style.font,
                        style.weight,
                        px_size,
                        inv_scale,
                    );
                    out.push((trimmed, tw));
                    current.clear();
                    current_w = 0.0;

                    if token_w <= limit + 0.01 {
                        current.push_str(token);
                        current_w = token_w;
                    } else {
                        self.push_broken_word(
                            token,
                            style,
                            limit,
                            px_size,
                            inv_scale,
                            &mut out,
                            &mut current,
                            &mut current_w,
                        );
                    }
                }
            }

            if !current.is_empty() || out.is_empty() {
                let w = self.measure_run_width(
                    &current,
                    style.font,
                    style.weight,
                    px_size,
                    inv_scale,
                );
                out.push((current, w));
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn push_broken_word(
        &self,
        word: &str,
        style: &TextStyle,
        limit: f32,
        px_size: f32,
        inv_scale: f32,
        out: &mut Vec<(String, f32)>,
        current: &mut String,
        current_w: &mut f32,
    ) {
        let shaped_adv = self.primary_face(style.font).map(|face| {
            face.char_advances(
                word,
                style.weight,
                px_size * inv_scale,
                style.font.letter_spacing(),
            )
        });
        let mut prev: Option<char> = None;
        for (idx, ch) in word.chars().enumerate() {
            let step = match &shaped_adv {
                Some(advs) => advs[idx],
                None => self.measure_char_step(ch, prev, style.font, style.weight, px_size, inv_scale),
            };
            if !current.is_empty() && *current_w + step > limit {
                out.push((std::mem::take(current), *current_w));
                let fresh_step = match &shaped_adv {
                    Some(advs) => advs[idx],
                    None => self.measure_char_step(ch, None, style.font, style.weight, px_size, inv_scale),
                };
                current.push(ch);
                *current_w = fresh_step;
                prev = Some(ch);
            } else {
                current.push(ch);
                *current_w += step;
                prev = Some(ch);
            }
        }
    }

    pub(crate) fn vertical_metrics(&self, font_kind: FontKind, px_size: f32) -> (f32, f32) {
        if let Some(face) = self.primary_face(font_kind) {
            return face.vertical_metrics(FontWeight::Regular, px_size);
        }
        if let Some(font) = self.font_for(font_kind) {
            let scaled = font.as_scaled(Self::css_px_scale(font, px_size));
            (scaled.ascent(), scaled.descent())
        } else {
            (px_size * 0.8, -px_size * 0.2)
        }
    }

    fn rasterize_uncached(
        &self,
        ch: char,
        font_kind: FontKind,
        weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph> {
        if ch.is_control() || ch.is_whitespace() {
            return None;
        }
        let clamped_px = px_size.clamp(8, 256);
        let scale_f = f32::from(clamped_px);
        let weight_bump = Self::extra_weight_advance(weight);

        if let Some(face) = self.primary_face(font_kind) {
            let gid = face.glyph_id(ch);
            if gid == 0 {
                if let Some(sym) = rasterize_symbol_glyph(ch, clamped_px, weight) {
                    return Some(sym);
                }
            }
            let mut raster = face.rasterize(gid, weight, clamped_px)?;
            raster.advance = face.advance(ch, weight, scale_f, 0.0).unwrap_or(0.0);
            return Some(raster);
        }

        if let Some(font) = self.font_for(font_kind) {
            let scale = Self::css_px_scale(font, scale_f);
            let scaled = font.as_scaled(scale);
            let gid: GlyphId = font.glyph_id(ch);
            if gid == GlyphId(0) {
                if let Some(sym) = rasterize_symbol_glyph(ch, clamped_px, weight) {
                    return Some(sym);
                }
            }
            let advance = scaled.h_advance(gid) + weight_bump;
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(0.0, 0.0));
            let outlined = font.outline_glyph(glyph)?;
            let bb = outlined.px_bounds();
            let width = bb.width().ceil().max(0.0) as u32;
            let height = bb.height().ceil().max(0.0) as u32;
            if width == 0 || height == 0 {
                return None;
            }
            let mut alpha = vec![0u8; (width * height) as usize];
            outlined.draw(|x, y, coverage| {
                if x < width && y < height {
                    let idx = (y * width + x) as usize;
                    let val = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
                    alpha[idx] = alpha[idx].max(val);
                }
            });

            let (final_width, final_alpha) = embolden_horizontal(width, height, alpha, weight);
            return Some(RasterizedGlyph {
                width: final_width,
                height,
                offset_x: bb.min.x,
                offset_y: bb.min.y,
                advance,
                alpha: final_alpha,
                is_color: false,
            });
        }

        Some(rasterize_fallback_glyph(ch, font_kind, weight, clamped_px))
    }
    fn layout_text_origin(
        &self,
        text: &str,
        style: &TextStyle,
        bounds: Rect,
        scale: f32,
    ) -> Vec<PositionedGlyph> {
        let inv_scale = 1.0 / scale;
        let px_size = (style.size * scale).round().clamp(8.0, 256.0) as u16;
        if !self.is_simple_text(text, style.font) {
            let rich = Self::rich_from_plain(text, style);
            let width = (bounds.width > 0.0).then_some(bounds.width);
            return self
                .rich_layout(&rich, width)
                .glyphs
                .iter()
                .map(|g| PositionedGlyph {
                    ch: g.ch,
                    font: style.font,
                    weight: style.weight,
                    px_size,
                    x: bounds.x + g.x,
                    y: bounds.y + g.y,
                    shaped: g.shaped,
                })
                .collect();
        }
        let use_var_face = self.primary_face(style.font).is_some();
        let (layout_size, layout_inv_scale) = if use_var_face {
            (style.size.clamp(1.0, 256.0), 1.0)
        } else {
            (f32::from(px_size), inv_scale)
        };
        let max_width = if bounds.width > 0.0 {
            Some(bounds.width)
        } else {
            None
        };

        let lines = self.wrap_lines(text, style, max_width, layout_size, layout_inv_scale);
        let line_h = (style.size * style.line_height).max(1.0);
        let first_baseline_y = if use_var_face {
            bounds.y + self.baseline_in_line(style.font, layout_size, line_h)
        } else {
            let (ascent_px, descent_px) = self.vertical_metrics(style.font, layout_size);
            let asc = (ascent_px * layout_inv_scale).round();
            let desc = (-descent_px * layout_inv_scale).round();
            let half_leading = ((line_h - (asc + desc)) * 0.5).floor();
            bounds.y + half_leading + asc
        };

        let mut positioned = Vec::with_capacity(text.len());
        for (line_idx, (line, line_width)) in lines.iter().enumerate() {
            let line_top = bounds.y + line_idx as f32 * line_h;
            if bounds.height > 0.0 && line_idx > 0 && line_top >= bounds.bottom() {
                break;
            }
            let baseline_y = first_baseline_y + line_idx as f32 * line_h;
            let start_x = if bounds.width > 0.0 {
                match style.align {
                    TextAlign::Left => bounds.x,
                    TextAlign::Center => bounds.x + (bounds.width - *line_width) * 0.5,
                    TextAlign::Right => bounds.x + (bounds.width - *line_width),
                }
            } else {
                bounds.x
            };

            let mut pen_x = start_x;
            if let Some(face) = self.primary_face(style.font) {
                let advances =
                    face.char_advances(line, style.weight, layout_size, style.font.letter_spacing());
                for (ch, adv) in line.chars().zip(advances) {
                    if ch == '\r' {
                        continue;
                    }
                    if !ch.is_control() && !ch.is_whitespace() {
                        positioned.push(PositionedGlyph {
                            ch,
                            font: style.font.base(),
                            weight: style.weight,
                            px_size,
                            x: pen_x,
                            y: baseline_y,
                            shaped: None,
                        });
                    }
                    pen_x += adv;
                }
                continue;
            }
            let mut prev: Option<char> = None;
            for ch in line.chars() {
                if ch == '\r' {
                    continue;
                }
                if ch == '\t' {
                    let step = self.measure_char_step(
                        '\t',
                        None,
                        style.font,
                        style.weight,
                        layout_size,
                        layout_inv_scale,
                    );
                    pen_x += step;
                    prev = None;
                    continue;
                }
                if let Some(font) = self.font_for(style.font) {
                    let scaled = font.as_scaled(Self::css_px_scale(font, layout_size));
                    let gid = font.glyph_id(ch);
                    if let Some(p) = prev {
                        pen_x += scaled.kern(font.glyph_id(p), gid) * layout_inv_scale;
                    }
                    if !ch.is_control() && !ch.is_whitespace() {
                        positioned.push(PositionedGlyph {
                            ch,
                            font: style.font,
                            weight: style.weight,
                            px_size,
                            x: pen_x,
                            y: baseline_y,
                            shaped: None,
                        });
                    }
                    let extra = if ch.is_whitespace() {
                        0.0
                    } else {
                        Self::extra_weight_advance(style.weight)
                    };
                    if gid == GlyphId(0) && ch == '↵' {
                        pen_x += layout_size * layout_inv_scale * 0.86 + extra;
                    } else {
                        pen_x += scaled.h_advance(gid) * layout_inv_scale + extra;
                    }
                } else {
                    if !ch.is_control() && !ch.is_whitespace() {
                        positioned.push(PositionedGlyph {
                            ch,
                            font: style.font,
                            weight: style.weight,
                            px_size,
                            x: pen_x,
                            y: baseline_y,
                            shaped: None,
                        });
                    }
                    let step = self.measure_char_step(
                        ch,
                        prev,
                        style.font,
                        style.weight,
                        layout_size,
                        layout_inv_scale,
                    );
                    pen_x += step;
                }
                prev = Some(ch);
            }
        }
        positioned
    }
}

impl TextMeasurer for FontEngine {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextMetrics {
        let size = style.size.clamp(1.0, 256.0);
        let line_h = (size * style.line_height).max(1.0);
        if text.is_empty() {
            return TextMetrics {
                width: 0.0,
                height: line_h,
                line_count: 1,
            };
        }

        let effective_max_width = if style.wrap {
            max_width.filter(|&w| w > 0.0)
        } else {
            None
        };
        let key = MeasureKey {
            text_hash: hash_text(text),
            text_len: text.len(),
            font: style.font,
            weight: style.weight,
            size_bits: f32_bits(size),
            line_height_bits: f32_bits(style.line_height),
            wrap: style.wrap,
            max_width_bits: effective_max_width.map_or(0, f32_bits),
        };

        if let Some((cached_text, metrics)) = self.measure_cache.read().get(&key) {
            if cached_text == text {
                return *metrics;
            }
        }

        let (widest, line_count) = if self.is_simple_text(text, style.font) {
            let lines = self.wrap_lines(text, style, effective_max_width, size, 1.0);
            let widest = lines.iter().map(|(_, w)| *w).fold(0.0f32, f32::max);
            (widest, lines.len().max(1))
        } else {
            let layout =
                self.rich_layout(&Self::rich_from_plain(text, style), effective_max_width);
            (layout.width, layout.lines.len())
        };
        let metrics = TextMetrics {
            width: (widest * 64.0).ceil() / 64.0,
            height: line_count as f32 * line_h,
            line_count,
        };

        self.measure_cache
            .write()
            .insert(key, (text.to_string(), metrics));
        metrics
    }

    fn layout_rich(&self, text: &RichText, max_width: Option<f32>) -> Arc<RichLayout> {
        self.rich_layout(text, max_width)
    }

    fn caret_offsets(&self, text: &str, style: &TextStyle) -> Vec<f32> {
        if let Some(offsets) = self.shaped_caret_offsets(text, style) {
            return offsets;
        }
        let size = style.size.clamp(1.0, 256.0);
        if let Some(face) = self.primary_face(style.font) {
            let advances =
                face.char_advances(text, style.weight, size, style.font.letter_spacing());
            let mut x = 0.0f32;
            let mut offsets = Vec::with_capacity(advances.len() + 1);
            offsets.push(x);
            for adv in advances {
                x += adv;
                offsets.push(x);
            }
            return offsets;
        }
        let mut x = 0.0f32;
        let mut prev: Option<char> = None;
        let mut offsets = Vec::with_capacity(text.len() + 1);
        offsets.push(x);
        for ch in text.chars() {
            x += self.measure_char_step(ch, prev, style.font, style.weight, size, 1.0);
            prev = Some(ch);
            offsets.push(x);
        }
        offsets
    }
}

impl GlyphRasterizer for FontEngine {
    fn layout_text(
        &self,
        text: &str,
        style: &TextStyle,
        bounds: Rect,
        scale_factor: f32,
    ) -> Vec<PositionedGlyph> {
        if text.is_empty() {
            return Vec::new();
        }
        let scale = scale_factor.max(0.25);
        let origin_bounds = Rect::new(0.0, 0.0, bounds.width.max(0.0), bounds.height.max(0.0));
        let key = LayoutKey {
            text_hash: hash_text(text),
            text_len: text.len(),
            font: style.font,
            weight: style.weight,
            size_bits: f32_bits(style.size),
            line_height_bits: f32_bits(style.line_height),
            align: text_align_key(style.align),
            wrap: style.wrap,
            width_bits: f32_bits(origin_bounds.width),
            height_bits: f32_bits(origin_bounds.height),
            scale_bits: f32_bits(scale),
        };

        if let Some((cached_text, cached_glyphs)) = self.layout_cache.read().get(&key) {
            if cached_text == text {
                return shift_glyphs(cached_glyphs, bounds.x, bounds.y);
            }
        }

        let mut positioned = self.layout_text_origin(text, style, origin_bounds, scale);
        self.layout_cache
            .write()
            .insert(key, (text.to_string(), positioned.clone()));

        if bounds.x != 0.0 || bounds.y != 0.0 {
            for glyph in &mut positioned {
                glyph.x += bounds.x;
                glyph.y += bounds.y;
            }
        }
        positioned
    }

    fn rasterize_glyph(
        &self,
        ch: char,
        font: FontKind,
        weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph> {
        let clamped_px = px_size.clamp(8, 256);
        let base_font = font.base();
        let key = (ch, base_font, weight, clamped_px);
        if let Some(cached) = self.cache.read().get(&key) {
            return cached.clone();
        }
        let raster = self.rasterize_uncached(ch, base_font, weight, clamped_px);
        self.cache.write().insert(key, raster.clone());
        raster
    }

    fn rasterize_shaped(
        &self,
        glyph: FaceGlyph,
        weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph> {
        let face = faces::face(glyph.face)?;
        let mut raster = face.rasterize(glyph.glyph, weight, px_size.clamp(8, 256))?;
        if !raster.is_color && !face.has_weight_axis() {
            let alpha = std::mem::take(&mut raster.alpha);
            (raster.width, raster.alpha) =
                embolden_horizontal(raster.width, raster.height, alpha, weight);
        }
        Some(raster)
    }

    fn layout_rich_glyphs(&self, text: &RichText, max_width: f32) -> Arc<RichLayout> {
        self.rich_layout(text, Some(max_width))
    }
}

pub(crate) fn hash_text(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut hash = 0x9e37_79b9_7f4a_7c15u64 ^ (bytes.len() as u64);
    let (chunks, rem) = bytes.as_chunks::<8>();
    for &chunk in chunks {
        let word = u64::from_ne_bytes(chunk);
        hash ^= word;
        hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        hash ^= hash >> 31;
    }
    if !rem.is_empty() {
        let mut buf = [0u8; 8];
        buf[..rem.len()].copy_from_slice(rem);
        hash ^= u64::from_ne_bytes(buf);
        hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        hash ^= hash >> 31;
    }
    hash
}

fn f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

fn text_align_key(align: TextAlign) -> u8 {
    match align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
    }
}

fn shift_glyphs(glyphs: &[PositionedGlyph], dx: f32, dy: f32) -> Vec<PositionedGlyph> {
    glyphs
        .iter()
        .map(|g| PositionedGlyph {
            ch: g.ch,
            font: g.font,
            weight: g.weight,
            px_size: g.px_size,
            x: g.x + dx,
            y: g.y + dy,
            shaped: g.shaped,
        })
        .collect()
}

fn load_first_font(candidates: &[&str]) -> Option<FontVec> {
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = FontVec::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}

fn tokenize_for_wrap(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let is_ws = bytes[i] == b' ' || bytes[i] == b'\t';
        while i < bytes.len() {
            let cur_ws = bytes[i] == b' ' || bytes[i] == b'\t';
            if cur_ws != is_ws {
                break;
            }
            i += 1;
        }
        tokens.push(&line[start..i]);
    }
    tokens
}

fn rasterize_symbol_glyph(ch: char, px_size: u16, weight: FontWeight) -> Option<RasterizedGlyph> {
    if ch != '↵' {
        return None;
    }
    let s = f32::from(px_size.clamp(8, 128));
    let w = (s * 0.78).round().max(7.0) as u32;
    let h = (s * 0.72).round().max(7.0) as u32;
    let stroke = (s * 0.085).clamp(1.0, 3.0);
    let mut alpha = vec![0u8; (w * h) as usize];

    let mut draw_seg = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;
        let half = stroke * 0.5;
        for py in 0..h {
            for px in 0..w {
                let cx = px as f32 + 0.5;
                let cy = py as f32 + 0.5;
                let t = if len_sq > 0.0001 {
                    (((cx - x0) * dx + (cy - y0) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dist = (cx - (x0 + dx * t)).hypot(cy - (y0 + dy * t));
                let cov = (half + 0.65 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = (py * w + px) as usize;
                    alpha[idx] = alpha[idx].max((cov * 255.0).round() as u8);
                }
            }
        }
    };

    let rx = w as f32 * 0.84;
    let ty = h as f32 * 0.22;
    let my = h as f32 * 0.64;
    let lx = w as f32 * 0.20;
    let head = h as f32 * 0.24;

    draw_seg(rx, ty, rx, my);
    draw_seg(rx, my, lx, my);
    draw_seg(lx, my, lx + head, my - head);
    draw_seg(lx, my, lx + head, my + head);

    let (final_w, final_alpha) = embolden_horizontal(w, h, alpha, weight);
    Some(RasterizedGlyph {
        width: final_w,
        height: h,
        offset_x: (s * 0.05).round(),
        offset_y: -(h as f32 * 0.90),
        advance: s * 0.86,
        alpha: final_alpha,
        is_color: false,
    })
}

fn embolden_horizontal(
    width: u32,
    height: u32,
    alpha: Vec<u8>,
    weight: FontWeight,
) -> (u32, Vec<u8>) {
    let blend_num: u16 = match weight {
        FontWeight::Regular | FontWeight::Medium => return (width, alpha),
        FontWeight::SemiBold => 204,
        FontWeight::Bold => 255,
    };
    let new_w = width + 1;
    let mut out = vec![0u8; (new_w * height) as usize];
    for y in 0..height {
        for x in 0..new_w {
            let curr = if x < width {
                alpha[(y * width + x) as usize]
            } else {
                0
            };
            let left = if x > 0 {
                alpha[(y * width + (x - 1)) as usize]
            } else {
                0
            };
            let shifted = ((u16::from(left) * blend_num) / 255) as u8;
            out[(y * new_w + x) as usize] = curr.max(shifted);
        }
    }
    (new_w, out)
}

fn fallback_advance(ch: char, font_kind: FontKind, px_size: f32) -> f32 {
    if ch == '\t' {
        return px_size * 2.4;
    }
    if font_kind.is_mono() {
        px_size * 0.60
    } else {
        match ch {
            'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => px_size * 0.30,
            'm' | 'M' | 'w' | 'W' => px_size * 0.78,
            ' ' => px_size * 0.32,
            _ => px_size * 0.56,
        }
    }
}

fn fallback_pattern_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'O' | '0' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

fn rasterize_fallback_glyph(
    ch: char,
    font_kind: FontKind,
    weight: FontWeight,
    px_size: u16,
) -> RasterizedGlyph {
    let scale_f = f32::from(px_size);
    let width = ((scale_f * 0.5).round() as u32).max(5);
    let height = ((scale_f * 0.7).round() as u32).max(7);
    let pattern = fallback_pattern_5x7(ch);
    let mut alpha = vec![0u8; (width * height) as usize];

    for y in 0..height {
        let row_idx = ((y as usize) * 7 / height as usize).min(6);
        let row_bits = pattern[row_idx];
        for x in 0..width {
            let col_idx = ((x as usize) * 5 / width as usize).min(4);
            let mask = 1u8 << (4 - col_idx);
            if row_bits & mask != 0 {
                alpha[(y * width + x) as usize] = 255;
            }
        }
    }

    let (final_width, final_alpha) = embolden_horizontal(width, height, alpha, weight);
    let advance =
        fallback_advance(ch, font_kind, scale_f) + FontEngine::extra_weight_advance(weight);
    RasterizedGlyph {
        width: final_width,
        height,
        offset_x: 1.0,
        offset_y: -(height as f32),
        advance,
        alpha: final_alpha,
        is_color: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_and_layout_cache_hits_and_shifted_origins() {
        let engine = FontEngine::new();
        let style = TextStyle {
            font: FontKind::Sans,
            size: 14.0,
            weight: FontWeight::SemiBold,
            line_height: 1.45,
            align: TextAlign::Center,
            wrap: true,
            ..TextStyle::default()
        };
        let text = "Roger native text layout cache verification across multiple lines";

        let first_metrics = engine.measure(text, &style, Some(140.0));
        assert_eq!(engine.measure_cache.read().len(), 1);
        let second_metrics = engine.measure(text, &style, Some(140.0));
        assert_eq!(engine.measure_cache.read().len(), 1);
        assert_eq!(first_metrics, second_metrics);

        let origin_a = Rect::new(12.5, 24.0, 140.0, 120.0);
        let origin_b = Rect::new(182.5, 96.5, 140.0, 120.0);
        let dx = origin_b.x - origin_a.x;
        let dy = origin_b.y - origin_a.y;

        let glyphs_a = engine.layout_text(text, &style, origin_a, 2.0);
        assert_eq!(engine.layout_cache.read().len(), 1);
        let glyphs_b = engine.layout_text(text, &style, origin_b, 2.0);
        assert_eq!(engine.layout_cache.read().len(), 1);
        assert!(!glyphs_a.is_empty());
        assert_eq!(glyphs_a.len(), glyphs_b.len());

        for (ga, gb) in glyphs_a.iter().zip(glyphs_b.iter()) {
            assert_eq!(ga.ch, gb.ch);
            assert_eq!(ga.font, gb.font);
            assert_eq!(ga.weight, gb.weight);
            assert_eq!(ga.px_size, gb.px_size);
            assert!((gb.x - (ga.x + dx)).abs() < 1e-4);
            assert!((gb.y - (ga.y + dy)).abs() < 1e-4);
        }

        engine.clear_cache();
        assert!(engine.measure_cache.read().is_empty());
        assert!(engine.layout_cache.read().is_empty());
    }

    #[test]
    fn text_caches_evict_when_exceeding_bound() {
        let engine = FontEngine::fallback_only();
        let style = TextStyle::default();
        let bounds = Rect::new(0.0, 0.0, 200.0, 40.0);

        for i in 0..=MAX_TEXT_CACHE_ENTRIES {
            let sample = format!("entry-{i}");
            let _ = engine.measure(&sample, &style, Some(200.0));
            let _ = engine.layout_text(&sample, &style, bounds, 1.0);
        }

        assert_eq!(engine.measure_cache.read().len(), 1);
        assert_eq!(engine.layout_cache.read().len(), 1);
    }

    #[test]
    fn semibold_and_bold_measure_matches_retina_layout_span() {
        let engine = FontEngine::new();
        let text = "Add discount codes to the basket";
        for weight in [FontWeight::Regular, FontWeight::SemiBold, FontWeight::Bold] {
            let style = TextStyle {
                font: FontKind::Sans,
                size: 14.0,
                weight,
                line_height: 1.4,
                align: TextAlign::Center,
                wrap: false,
                ..TextStyle::default()
            };
            let metrics = engine.measure(text, &style, None);
            let glyphs = engine.layout_text(text, &style, Rect::new(0.0, 0.0, metrics.width, 24.0), 2.0);
            assert!(!glyphs.is_empty());
            let first_x = glyphs.first().unwrap().x;
            assert!(
                first_x.abs() < 1.5,
                "centered {weight:?} drifted to x={first_x} (measured width={})",
                metrics.width
            );
        }
    }

    #[test]
    fn widths_and_baselines_match_chromium_across_sizes_and_weights() {
        let engine = FontEngine::new();
        if !engine.has_sans_font() {
            return;
        }
        let chromium: &[(f32, FontWeight, f32, f32)] = &[
            (10.0, FontWeight::Regular, 98.172, 76.250),
            (10.0, FontWeight::Medium, 100.141, 77.828),
            (10.0, FontWeight::SemiBold, 102.109, 79.422),
            (11.0, FontWeight::Regular, 106.766, 82.969),
            (11.0, FontWeight::Medium, 108.938, 84.703),
            (11.0, FontWeight::SemiBold, 111.094, 86.453),
            (12.0, FontWeight::Regular, 115.125, 89.531),
            (12.0, FontWeight::Medium, 117.500, 91.422),
            (12.0, FontWeight::SemiBold, 119.859, 93.328),
            (13.0, FontWeight::Regular, 123.266, 95.922),
            (13.0, FontWeight::Medium, 125.844, 97.984),
            (13.0, FontWeight::SemiBold, 128.391, 100.047),
            (14.0, FontWeight::Regular, 131.453, 102.344),
            (14.0, FontWeight::Medium, 134.234, 104.563),
            (14.0, FontWeight::SemiBold, 136.969, 106.781),
            (16.0, FontWeight::Regular, 147.563, 114.984),
            (16.0, FontWeight::Medium, 150.734, 117.516),
            (16.0, FontWeight::SemiBold, 153.859, 120.063),
            (18.0, FontWeight::Regular, 163.344, 127.422),
            (18.0, FontWeight::Medium, 166.922, 130.281),
            (18.0, FontWeight::SemiBold, 170.578, 133.172),
            (20.0, FontWeight::Regular, 177.750, 138.938),
            (20.0, FontWeight::Medium, 181.953, 142.188),
            (20.0, FontWeight::SemiBold, 186.125, 145.391),
        ];
        let body_ls = |text: &str| -0.143 * text.chars().count() as f32;
        for &(sz, wt, exp_tick, exp_av) in chromium {
            let tick_norm = engine.measure_run_width(
                "Tick two to compare",
                FontKind::Sans.normal(),
                wt,
                sz,
                1.0,
            );
            let av_norm = engine.measure_run_width(
                "AVATAR To Wait",
                FontKind::Sans.normal(),
                wt,
                sz,
                1.0,
            );
            assert!(
                (tick_norm - exp_tick).abs() < 0.2,
                "normal sz={sz} wt={wt:?} Tick={tick_norm:.3} expected {exp_tick:.3}"
            );
            assert!(
                (av_norm - exp_av).abs() < 0.2,
                "normal sz={sz} wt={wt:?} AVATAR={av_norm:.3} expected {exp_av:.3}"
            );
            let tick = engine.measure_run_width("Tick two to compare", FontKind::Sans, wt, sz, 1.0);
            let av = engine.measure_run_width("AVATAR To Wait", FontKind::Sans, wt, sz, 1.0);
            let exp_tick = exp_tick + body_ls("Tick two to compare");
            let exp_av = exp_av + body_ls("AVATAR To Wait");
            assert!(
                (tick - exp_tick).abs() < 0.2,
                "sz={sz} wt={wt:?} Tick={tick:.3} expected {exp_tick:.3}"
            );
            assert!(
                (av - exp_av).abs() < 0.2,
                "sz={sz} wt={wt:?} AV={av:.3} expected {exp_av:.3}"
            );
        }
        assert_eq!(engine.baseline_in_line(FontKind::Sans, 12.0, 16.2), 12.0);
        assert_eq!(engine.baseline_in_line(FontKind::Sans, 13.5, 19.575), 14.0);
        assert_eq!(engine.baseline_in_line(FontKind::Sans, 16.0, 21.6), 16.0);
    }
}
