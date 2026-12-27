use crate::QuadInstance;
use roger_core::{Color, PixelSpriteKind, RasterizedGlyph, Rect};
use std::sync::OnceLock;

const ROGER_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn decoded_roger_icon() -> Option<&'static image::RgbaImage> {
    static ICON: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
    ICON.get_or_init(|| {
        image::load_from_memory(ROGER_ICON_PNG)
            .ok()
            .map(|img| img.into_rgba8())
    })
    .as_ref()
}

pub fn rasterize_roger_app_icon(px_size: u16) -> Option<RasterizedGlyph> {
    let side = u32::from(px_size.clamp(4, 256));
    let src = decoded_roger_icon()?;
    let mut resized =
        image::imageops::resize(src, side, side, image::imageops::FilterType::Nearest);
    let r = side as f32 * 0.25;
    let half = side as f32 * 0.5;
    let inner = half - r;
    for y in 0..side {
        for x in 0..side {
            let px = (x as f32 + 0.5 - half).abs() - inner;
            let py = (y as f32 + 0.5 - half).abs() - inner;
            if px > 0.0 && py > 0.0 {
                let d = px.hypot(py) - r;
                if d > 0.5 {
                    resized.get_pixel_mut(x, y).0[3] = 0;
                } else if d > -0.5 {
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    let a = resized.get_pixel(x, y).0[3] as f32 * cov;
                    resized.get_pixel_mut(x, y).0[3] = a.round() as u8;
                }
            }
        }
    }
    Some(RasterizedGlyph {
        width: side,
        height: side,
        offset_x: 0.0,
        offset_y: 0.0,
        advance: 0.0,
        alpha: resized.into_raw(),
        is_color: true,
    })
}

pub const ROGER_APP_AVATAR_ROWS: [&str; 16] = [
    "................",
    "...GG......GG...",
    "...GG......GG...",
    "....G......G....",
    ".....G....G.....",
    "..HGGDDGGDDGDG..",
    "..HGGGGGGGGGGG..",
    "G.GVVVVVVVVVVG.G",
    "G.GVGGGGGGGGVG.G",
    "G.GVVVVVVVVVVG.G",
    "DDGGGGGGGGGGGGDD",
    "DDGGGGGGGGGGGGDD",
    "..GGGGGGGGGGGG..",
    "..DGGGGGGGGGDD..",
    "..DDGGGGGGGDDD..",
    "................",
];

pub const ROGER_GOLD: Color = rgb8(0xd4, 0x9a, 0x24);
pub const ROGER_BRONZE: Color = rgb8(0x45, 0x22, 0x0d);
pub const ROGER_HIGHLIGHT: Color = rgb8(0xea, 0xd2, 0x92);
pub const ROGER_VISOR: Color = rgb8(0x15, 0x16, 0x19);
/// Complementary cosmic navy backdrop opposing Roger's amber-gold palette (matches roger commit 5c21a228).
pub const ROGER_ICON_BG: Color = rgb8(0x10, 0x19, 0x2d);

#[derive(Clone, Copy)]
pub struct CrewPalette {
    pub body: Color,
    pub mid: Color,
    pub highlight: Color,
    pub visor: Color,
}

const CREW_PALETTES: [CrewPalette; 10] = [
    CrewPalette {
        body: rgb8(0x3f, 0xb9, 0x50),
        mid: rgb8(0x26, 0x7a, 0x34),
        highlight: rgb8(0xa7, 0xf3, 0xb5),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0x7f, 0x8a, 0xf2),
        mid: rgb8(0x51, 0x5b, 0xc4),
        highlight: rgb8(0xcf, 0xd4, 0xff),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0x22, 0xd3, 0xee),
        mid: rgb8(0x0e, 0x8e, 0xa3),
        highlight: rgb8(0xb4, 0xf5, 0xff),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0xfb, 0x92, 0x3c),
        mid: rgb8(0xbc, 0x5c, 0x15),
        highlight: rgb8(0xfe, 0xd7, 0xaa),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0xa7, 0x8b, 0xfa),
        mid: rgb8(0x6f, 0x4e, 0xc9),
        highlight: rgb8(0xe4, 0xd8, 0xff),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0xf4, 0x72, 0xb6),
        mid: rgb8(0xb5, 0x3f, 0x7d),
        highlight: rgb8(0xfb, 0xcf, 0xe8),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0x2d, 0xd4, 0xbf),
        mid: rgb8(0x0f, 0x8c, 0x7d),
        highlight: rgb8(0xb5, 0xf5, 0xec),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0x60, 0xa5, 0xfa),
        mid: rgb8(0x2c, 0x68, 0xb8),
        highlight: rgb8(0xcc, 0xe3, 0xff),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0xa3, 0xe6, 0x35),
        mid: rgb8(0x62, 0x94, 0x16),
        highlight: rgb8(0xe0, 0xf9, 0xb5),
        visor: ROGER_VISOR,
    },
    CrewPalette {
        body: rgb8(0xf8, 0x71, 0x71),
        mid: rgb8(0xb8, 0x3c, 0x3c),
        highlight: rgb8(0xfe, 0xca, 0xca),
        visor: ROGER_VISOR,
    },
];

const CREW_BOT_ROWS: [[&str; 16]; 19] = [
    [
        "................",
        ".......HH.......",
        ".......BB.......",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHHHHHHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "................",
        "....MM....MM....",
        "................",
        "................",
    ],
    [
        "................",
        "......MMMM......",
        ".....MMMMMM.....",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        ".B.BVHHVVHHVB.B.",
        ".B.BVVVVVVVVB.B.",
        ".B.BBBBBBBBBB.B.",
        ".M.BBBBBBBBBB.M.",
        "...BBBVVVVBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        "..BBBB....BBBB..",
        ".BVVVVB..BVVVVB.",
        ".BVHHVB..BVHHVB.",
        ".BVHHVB..BVHHVB.",
        ".BVVVVB..BVVVVB.",
        "..BBBB....BBBB..",
        "................",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "......BBBB......",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        ".BBBBBBBBBBBBBB.",
        ".BVVVVBBBBVVVVB.",
        ".BVHHVBBBBVHHVB.",
        ".BVVVVBBBBVVVVB.",
        ".BBBBBBBBBBBBBB.",
        "..BBBBBBBBBBBB..",
        "....MMMMMMMM....",
        "................",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "...BVHHHHHHVB...",
        "...BVVVVVVVVB...",
        ".M.BBBBBBBBBB.M.",
        ".MM.BBBBBBBB.MM.",
        "..MMMMMMMMMMMM..",
        "....BBBBBBBB....",
        ".....BBBBBB.....",
        "................",
        "................",
    ],
    [
        "................",
        "...B........B...",
        "..BHB......BHB..",
        "...B........B...",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "...BVHHVVHHVB...",
        "...BVVVVVVVVB...",
        "...BBBBBBBBBB...",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "....HH....HH....",
        "....MM....MM....",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVBBVVVVB..",
        "..BVHHVBBVHHVB..",
        "..BVHHVBBVHHVB..",
        "..BVVVVBBVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BVBVBVVBVBVB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "...BVVVVVVVVB...",
        "...BBBBBBBBBB...",
        "................",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        "......BBBB......",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "..BVVVBBBBVVVB..",
        "..BVHHVBBVHHVB..",
        "..BBVVBBBBVVBB..",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....BBBBBB.....",
        "......MMMM......",
        "................",
        "................",
    ],
    [
        "................",
        "......BBBB......",
        ".....BVVVVB.....",
        ".....BVHHVB.....",
        ".....BVVVVB.....",
        "......BBBB......",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        "..BVVVVBBVVVVB..",
        "..BVHHVBBVHHVB..",
        "..BVVVVBBVVVVB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        "......BBBB......",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "...BBMMMMMMBB...",
        "...BMVVVVVVMB...",
        ".B.BMVHHHHVMB.B.",
        ".B.BMVHHHHVMB.B.",
        ".M.BMVVVVVVMB.M.",
        "...BBMMMMMMBB...",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BBMMMMMMMMBB..",
        "..BMVVVVVVVVMB..",
        "..BMVHHVVHHVMB..",
        "..BMVHHVVHHVMB..",
        "..BMVVVVVVVVMB..",
        "..BBMMMMMMMMBB..",
        "...BBBBBBBBBB...",
        ".....BBBBBB.....",
        "................",
        "....MMMMMMMM....",
        "................",
    ],
    [
        "................",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BVVVHHHHVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "..BB.BB..BB.BB..",
        "................",
        ".....MM..MM.....",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "..B.BBBBBBBB.B..",
        ".B..BVVVVVVB..B.",
        ".B..BVHVVHVB..B.",
        ".B..BVHVVHVB..B.",
        ".B..BVVVVVVB..B.",
        "..B.BBBBBBBB.B..",
        "....BBBBBBBB....",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "....B......B....",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBHBBHHBBHBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "....MMMMMMMM....",
        "................",
        "................",
    ],
    [
        "................",
        "...BB......BB...",
        "..BB........BB..",
        "................",
        "...BBBBBBBBBB...",
        ".BBBBBBBBBBBBBB.",
        ".BMMMMBBBBMMMMB.",
        ".BVHHVBBBBVHHVB.",
        ".BVVVVBBBBVVVVB.",
        ".BBBBBBBBBBBBBB.",
        ".BBBBBBBBBBBBBB.",
        "..BBBVVVVVVBBB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        "....BBBBBBBB....",
        "...B........B...",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVBBBBVVVB..",
        "..BVHVBBBBVHVB..",
        "..BVVVBBBBVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBVVVVVVBBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "...MM......MM...",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "..BBBB....BBBB..",
        ".BVHHVB..BVHHVB.",
        ".BVVVVB..BVVVVB.",
        "..BBBB....BBBB..",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "..BBVBBBBBBVBB..",
        "..BBBVVVVVVBBB..",
        "...BBBBBBBBBB...",
        "....MMMMMMMM....",
        "................",
        "................",
    ],
    [
        "................",
        ".....BBBBBB.....",
        "....B......B....",
        ".....BBBBBB.....",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
];

const fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

pub fn emit_pixel_art(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    bounds: Rect,
    scale: f32,
    sprite: PixelSpriteKind,
) {
    let logical_s = bounds.width.min(bounds.height);
    if logical_s <= 0.0 {
        return;
    }
    let s = (logical_s * scale).max(1.0);
    let ox = (bounds.x * scale + (bounds.width * scale - s) * 0.5).round();
    let oy = (bounds.y * scale + (bounds.height * scale - s) * 0.5).round();

    match sprite {
        PixelSpriteKind::RogerAppIcon => {
            if logical_s <= 48.0 {
                let radius = s * 0.25;
                out.push(QuadInstance {
                    bounds: [ox, oy, s, s],
                    clip_rect,
                    corner_radii: [radius; 4],
                    bg_color: ROGER_ICON_BG.to_array(),
                    border_color: [0.0; 4],
                    params: [0.0, 0.0, 4.0, 0.0],
                    uv_rect: [0.0; 4],
                });
                let k = (s * 0.88 / 16.0).round().max(1.0);
                let inner = if 16.0 * k <= s - 2.0 && 16.0 * k >= s * 0.72 {
                    16.0 * k
                } else {
                    (s * 0.84).round().max(1.0)
                };
                let sx = ox + ((s - inner) * 0.5).round();
                let sy = oy + ((s - inner) * 0.5).round();
                emit_roger_grid(out, clip_rect, sx, sy, inner, false, false, 1.0);
            } else {
                emit_roger_grid(out, clip_rect, ox, oy, s, false, false, 1.0);
            }
        }
        PixelSpriteKind::OrbitRoger {
            face,
            tick,
            centered,
            reduced,
        } => {
            crate::robot_faces::emit_roger_sprite(
                out,
                clip_rect,
                ox,
                oy,
                s,
                face.into(),
                tick,
                centered,
                reduced,
                1.0,
            );
        }
        PixelSpriteKind::CrewBot(idx) => {
            emit_crew_bot_grid(out, clip_rect, ox, oy, s, idx, false, 1.0);
        }
        PixelSpriteKind::CrewSprite {
            bot,
            palette,
            face,
            tick,
            calm,
            centered,
            reduced,
        } => {
            crate::robot_faces::emit_crew_sprite(
                out,
                clip_rect,
                ox,
                oy,
                s,
                bot,
                palette,
                face.into(),
                tick,
                calm,
                centered,
                reduced,
                1.0,
            );
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub fn emit_roger_grid(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    eyes_closed: bool,
    bright_tips_and_visor: bool,
    alpha: f32,
) {
    if size <= 0.0 || alpha <= 0.001 {
        return;
    }
    for (row_idx, row) in ROGER_APP_AVATAR_ROWS.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut x = 0usize;
        while x < bytes.len() {
            let Some(col) = roger_cell_color(bytes[x], x, row_idx, eyes_closed, bright_tips_and_visor) else {
                x += 1;
                continue;
            };
            let mut end = x + 1;
            while end < bytes.len()
                && roger_cell_color(bytes[end], end, row_idx, eyes_closed, bright_tips_and_visor)
                    == Some(col)
            {
                end += 1;
            }
            push_grid_run(
                out,
                clip_rect,
                origin_x,
                origin_y,
                size,
                16.0,
                x,
                end,
                row_idx,
                col.with_alpha(col.a * alpha),
            );
            x = end;
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub fn emit_crew_bot_grid(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    idx: u8,
    eyes_closed: bool,
    alpha: f32,
) {
    emit_crew_sprite_grid(
        out,
        clip_rect,
        origin_x,
        origin_y,
        size,
        idx,
        idx,
        eyes_closed,
        alpha,
    );
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub fn emit_crew_sprite_grid(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    bot_idx: u8,
    palette_idx: u8,
    eyes_closed: bool,
    alpha: f32,
) {
    if size <= 0.0 || alpha <= 0.001 {
        return;
    }
    let rows = &CREW_BOT_ROWS[(bot_idx as usize) % CREW_BOT_ROWS.len()];
    let pal = CREW_PALETTES[(palette_idx as usize) % CREW_PALETTES.len()];
    let top = rows
        .iter()
        .position(|row| row.bytes().any(|b| b != b'.'))
        .unwrap_or(0);
    let bottom = rows
        .iter()
        .rposition(|row| row.bytes().any(|b| b != b'.'))
        .map_or(16, |idx| idx + 1);
    let view_y = (top as f32 + bottom as f32 - 16.0) * 0.5;
    let oy = origin_y - (view_y * size / 16.0).round();

    for (row_idx, row) in rows.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut x = 0usize;
        while x < bytes.len() {
            let Some(col) = crew_cell_color(bytes[x], row_idx, pal, eyes_closed) else {
                x += 1;
                continue;
            };
            let mut end = x + 1;
            while end < bytes.len()
                && crew_cell_color(bytes[end], row_idx, pal, eyes_closed) == Some(col)
            {
                end += 1;
            }
            push_grid_run(
                out,
                clip_rect,
                origin_x,
                oy,
                size,
                16.0,
                x,
                end,
                row_idx,
                col.with_alpha(col.a * alpha),
            );
            x = end;
        }
    }
}

fn roger_cell_color(
    ch: u8,
    x: usize,
    y: usize,
    eyes_closed: bool,
    bright_tips_and_visor: bool,
) -> Option<Color> {
    if bright_tips_and_visor {
        let is_tip = (y == 1 || y == 2) && ((x == 3 || x == 4) || (x == 11 || x == 12));
        if is_tip {
            return Some(ROGER_HIGHLIGHT);
        }
        if y == 8 && (4..12).contains(&x) {
            return Some(if eyes_closed {
                ROGER_VISOR
            } else {
                ROGER_HIGHLIGHT
            });
        }
    } else if eyes_closed && y == 8 && (4..12).contains(&x) {
        return Some(ROGER_VISOR);
    }

    match ch {
        b'G' => Some(ROGER_GOLD),
        b'D' => Some(ROGER_BRONZE),
        b'H' => Some(ROGER_HIGHLIGHT),
        b'V' => Some(ROGER_VISOR),
        _ => None,
    }
}

fn crew_cell_color(ch: u8, y: usize, pal: CrewPalette, eyes_closed: bool) -> Option<Color> {
    match ch {
        b'B' => Some(pal.body),
        b'M' => Some(pal.mid),
        b'H' => {
            if eyes_closed && y >= 4 {
                Some(pal.visor)
            } else {
                Some(pal.highlight)
            }
        }
        b'V' => Some(pal.visor),
        _ => None,
    }
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
fn push_grid_run(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    grid_dim: f32,
    x0_cell: usize,
    x1_cell: usize,
    y_cell: usize,
    color: Color,
) {
    let x0 = origin_x + (x0_cell as f32 * size / grid_dim).round();
    let x1 = origin_x + (x1_cell as f32 * size / grid_dim).round();
    let y0 = origin_y + (y_cell as f32 * size / grid_dim).round();
    let y1 = origin_y + ((y_cell + 1) as f32 * size / grid_dim).round();
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    out.push(QuadInstance {
        bounds: [x0, y0, w, h],
        clip_rect,
        corner_radii: [0.0; 4],
        bg_color: color.to_array(),
        border_color: [0.0; 4],
        params: [0.0, 0.0, 4.0, 0.0],
        uv_rect: [0.0; 4],
    });
}
