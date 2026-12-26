use roger_core::Point;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::sync::LazyLock;

pub const SPRITE_SIZE: u8 = 16;
pub const STAGE_SIZE: f32 = 292.0;
pub const STAGE_CENTER: f32 = STAGE_SIZE / 2.0;
pub const INNER_RADIUS_SINGLE: f32 = 72.0;
pub const INNER_RADIUS_DUAL: f32 = 68.0;
pub const OUTER_RADIUS_DUAL: f32 = 118.0;
const INNER_RING_SLOTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewBot {
    Envoy,
    Vanguard,
    Nova,
    Sentinel,
    Orbit,
    Spark,
    Forge,
    Astro,
    Cipher,
    Prism,
    Bolt,
    Atlas,
    Spectre,
    Echo,
    Pixel,
    Titan,
    Gizmo,
    Flux,
    Zenith,
}

impl CrewBot {
    pub const ORDER: [Self; 19] = [
        Self::Envoy,
        Self::Vanguard,
        Self::Nova,
        Self::Sentinel,
        Self::Orbit,
        Self::Spark,
        Self::Forge,
        Self::Astro,
        Self::Cipher,
        Self::Prism,
        Self::Bolt,
        Self::Atlas,
        Self::Spectre,
        Self::Echo,
        Self::Pixel,
        Self::Titan,
        Self::Gizmo,
        Self::Flux,
        Self::Zenith,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Envoy => "envoy",
            Self::Vanguard => "vanguard",
            Self::Nova => "nova",
            Self::Sentinel => "sentinel",
            Self::Orbit => "orbit",
            Self::Spark => "spark",
            Self::Forge => "forge",
            Self::Astro => "astro",
            Self::Cipher => "cipher",
            Self::Prism => "prism",
            Self::Bolt => "bolt",
            Self::Atlas => "atlas",
            Self::Spectre => "spectre",
            Self::Echo => "echo",
            Self::Pixel => "pixel",
            Self::Titan => "titan",
            Self::Gizmo => "gizmo",
            Self::Flux => "flux",
            Self::Zenith => "zenith",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ORDER.into_iter().find(|bot| bot.id() == id)
    }

    pub fn sprite(self) -> &'static RobotSprite {
        &CREW_SPRITES[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.sprite().name
    }
}

/// Colours as CSS hex, one for each sprite ink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteColors {
    pub body: &'static str,
    pub shade: &'static str,
    pub highlight: &'static str,
    pub visor: &'static str,
    pub accent: &'static str,
}

const fn palette(
    body: &'static str,
    shade: &'static str,
    highlight: &'static str,
    accent: &'static str,
) -> PaletteColors {
    PaletteColors {
        body,
        shade,
        highlight,
        visor: "#151619",
        accent,
    }
}

pub const ROGER_PALETTE: PaletteColors = palette("#d49a24", "#a8721c", "#ead292", "#d49a24");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewPalette {
    Emerald,
    Indigo,
    Cyan,
    Tangerine,
    Violet,
    Rose,
    Teal,
    Sky,
    Lime,
    Coral,
}

impl CrewPalette {
    pub const ORDER: [Self; 10] = [
        Self::Emerald,
        Self::Indigo,
        Self::Cyan,
        Self::Tangerine,
        Self::Violet,
        Self::Rose,
        Self::Teal,
        Self::Sky,
        Self::Lime,
        Self::Coral,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Emerald => "emerald",
            Self::Indigo => "indigo",
            Self::Cyan => "cyan",
            Self::Tangerine => "tangerine",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Teal => "teal",
            Self::Sky => "sky",
            Self::Lime => "lime",
            Self::Coral => "coral",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ORDER.into_iter().find(|palette| palette.id() == id)
    }

    pub fn from_accent(accent: &str) -> Option<Self> {
        Self::ORDER
            .into_iter()
            .find(|palette| palette.colors().accent.eq_ignore_ascii_case(accent))
    }

    pub const fn colors(self) -> PaletteColors {
        match self {
            Self::Emerald => palette("#3fb950", "#267a34", "#a7f3b5", "#3fb950"),
            Self::Indigo => palette("#7f8af2", "#515bc4", "#cfd4ff", "#8c95ee"),
            Self::Cyan => palette("#22d3ee", "#0e8ea3", "#b4f5ff", "#22d3ee"),
            Self::Tangerine => palette("#fb923c", "#bc5c15", "#fed7aa", "#fb923c"),
            Self::Violet => palette("#a78bfa", "#6f4ec9", "#e4d8ff", "#a78bfa"),
            Self::Rose => palette("#f472b6", "#b53f7d", "#fbcfe8", "#f472b6"),
            Self::Teal => palette("#2dd4bf", "#0f8c7d", "#b5f5ec", "#2dd4bf"),
            Self::Sky => palette("#60a5fa", "#2c68b8", "#cce3ff", "#60a5fa"),
            Self::Lime => palette("#a3e635", "#629416", "#e0f9b5", "#a3e635"),
            Self::Coral => palette("#f87171", "#b83c3c", "#fecaca", "#f87171"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpriteInk {
    Body,
    Shade,
    Highlight,
    Visor,
}

impl SpriteInk {
    fn from_cell(cell: u8) -> Option<Self> {
        match cell {
            b'B' => Some(Self::Body),
            b'M' => Some(Self::Shade),
            b'H' => Some(Self::Highlight),
            b'V' => Some(Self::Visor),
            _ => None,
        }
    }
}

/// A one-cell-high run of sprite cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteRun {
    pub x: u8,
    pub y: u8,
    pub width: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RobotSprite {
    pub name: &'static str,
    pub rows: [&'static str; SPRITE_SIZE as usize],
    /// Cells lit for a happy face.
    pub joy: &'static [(u8, u8)],
    pub runs: Vec<(SpriteRun, SpriteInk)>,
    pub silhouette: Vec<SpriteRun>,
    /// Top of the 16-cell-high view that centres the sprite vertically.
    pub view_y: f32,
}

struct SpriteSource {
    name: &'static str,
    rows: [&'static str; SPRITE_SIZE as usize],
    joy: &'static [(u8, u8)],
}

impl From<SpriteSource> for RobotSprite {
    fn from(source: SpriteSource) -> Self {
        let silhouette = silhouette_runs(&source.rows);
        let top = silhouette.first().map_or(0, |run| run.y);
        let bottom = silhouette.last().map_or(SPRITE_SIZE, |run| run.y + 1);
        Self {
            name: source.name,
            rows: source.rows,
            joy: source.joy,
            runs: ink_runs(&source.rows),
            silhouette,
            view_y: (f32::from(top) + f32::from(bottom) - f32::from(SPRITE_SIZE)) / 2.0,
        }
    }
}

fn runs_by<K: PartialEq>(rows: &[&str], key: impl Fn(u8) -> Option<K>) -> Vec<(SpriteRun, K)> {
    let mut runs = Vec::new();
    for (y, row) in (0u8..).zip(rows) {
        let mut x = 0u8;
        for cells in row.as_bytes().chunk_by(|a, b| key(*a) == key(*b)) {
            let width = cells.len() as u8;
            if let Some(key) = key(cells[0]) {
                runs.push((SpriteRun { x, y, width }, key));
            }
            x += width;
        }
    }
    runs
}

fn ink_runs(rows: &[&str]) -> Vec<(SpriteRun, SpriteInk)> {
    runs_by(rows, SpriteInk::from_cell)
}

fn silhouette_runs(rows: &[&str]) -> Vec<SpriteRun> {
    runs_by(rows, |cell| (cell != b'.').then_some(()))
        .into_iter()
        .map(|(run, ())| run)
        .collect()
}

static ROGER_SPRITE: LazyLock<RobotSprite> = LazyLock::new(|| ROGER.into());
static CREW_SPRITES: LazyLock<[RobotSprite; 19]> =
    LazyLock::new(|| CrewBot::ORDER.map(|bot| crew_sprite(bot).into()));

pub fn roger_sprite() -> &'static RobotSprite {
    &ROGER_SPRITE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewIdentity {
    pub bot: CrewBot,
    pub palette: CrewPalette,
}

impl CrewIdentity {
    pub fn accent(self) -> &'static str {
        self.palette.colors().accent
    }
}

pub type CrewIdentities = HashMap<String, CrewIdentity>;

/// FNV-1a over UTF-16 units, so a thread gets the same robot as in the TypeScript app.
fn hash_string(prefix: &str, id: &str) -> u32 {
    prefix
        .encode_utf16()
        .chain(id.encode_utf16())
        .fold(2_166_136_261, |hash, unit| {
            (hash ^ u32::from(unit)).wrapping_mul(16_777_619)
        })
}

fn pick_unused<T: Copy + Eq + std::hash::Hash>(options: &[T], used: &HashSet<T>, hash: u32) -> T {
    let start = hash as usize % options.len();
    (0..options.len())
        .map(|step| options[(start + step) % options.len()])
        .find(|option| !used.contains(option))
        .unwrap_or(options[start])
}

/// why: identities in `previous` are kept so running bots never reshuffle when siblings spawn or retire.
pub fn resolve_crew_identities(task_ids: &[&str], previous: &CrewIdentities) -> CrewIdentities {
    let mut identities: CrewIdentities = task_ids
        .iter()
        .filter_map(|id| Some((id.to_string(), *previous.get(*id)?)))
        .collect();
    let mut used_bots: HashSet<_> = identities.values().map(|identity| identity.bot).collect();
    let mut used_palettes: HashSet<_> = identities
        .values()
        .map(|identity| identity.palette)
        .collect();
    for id in task_ids {
        if identities.contains_key(*id) {
            continue;
        }
        let bot = pick_unused(&CrewBot::ORDER, &used_bots, hash_string("crew-bot:", id));
        let palette = pick_unused(
            &CrewPalette::ORDER,
            &used_palettes,
            hash_string("crew-palette:", id),
        );
        used_bots.insert(bot);
        used_palettes.insert(palette);
        identities.insert(id.to_string(), CrewIdentity { bot, palette });
    }
    identities
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbitRing {
    Inner,
    Outer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSlot {
    pub ring: OrbitRing,
    pub radius: f32,
    /// Degrees clockwise from the top.
    pub start_angle: f32,
    pub duration_sec: f32,
    pub clockwise: bool,
}

/// Orbit slots for `count` threads, in thread order.
pub fn compute_orbit_layout(count: usize) -> Vec<OrbitSlot> {
    let has_outer_ring = count > INNER_RING_SLOTS;
    let inner_count = count.min(INNER_RING_SLOTS);
    (0..count)
        .map(|index| {
            if index < INNER_RING_SLOTS {
                OrbitSlot {
                    ring: OrbitRing::Inner,
                    radius: if has_outer_ring {
                        INNER_RADIUS_DUAL
                    } else {
                        INNER_RADIUS_SINGLE
                    },
                    start_angle: -35.0 + index as f32 * 360.0 / inner_count as f32,
                    duration_sec: if has_outer_ring { 220.0 } else { 200.0 },
                    clockwise: true,
                }
            } else {
                let outer_count = count - INNER_RING_SLOTS;
                let outer_index = index - INNER_RING_SLOTS;
                OrbitSlot {
                    ring: OrbitRing::Outer,
                    radius: OUTER_RADIUS_DUAL,
                    start_angle: 25.0 + outer_index as f32 * 360.0 / outer_count as f32,
                    duration_sec: 300.0,
                    clockwise: false,
                }
            }
        })
        .collect()
}

/// The arc a robot leaves behind it, from `start` to `end` in the direction of travel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrailArc {
    pub start: Point,
    pub end: Point,
    pub radius: f32,
    pub clockwise: bool,
}

pub fn compute_trail_arc(radius: f32, clockwise: bool, center: f32) -> TrailArc {
    let angle = if clockwise { -32.0 } else { 32.0 } * PI / 180.0;
    let tenths = |value: f32| (value * 10.0).round() / 10.0;
    TrailArc {
        start: Point::new(
            tenths(center + radius * angle.sin()),
            tenths(center - radius * angle.cos()),
        ),
        end: Point::new(center, center - radius),
        radius,
        clockwise,
    }
}

// why: exact copies of the sprites in the scripts/generate-robot-avatars.mjs of the TypeScript app; keep them in step.
const ROGER: SpriteSource = SpriteSource {
    name: "Roger",
    rows: [
        "................",
        ".......HH.......",
        ".......HH.......",
        "................",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        ".B.BVHHVVHHVB.B.",
        ".B.BVHHVVHHVB.B.",
        ".M.BVVVVVVVVB.M.",
        "...BBBBBBBBBB...",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
    ],
    joy: &[(5, 8), (4, 9), (6, 9), (10, 8), (11, 9), (9, 9)],
};

fn crew_sprite(bot: CrewBot) -> SpriteSource {
    match bot {
        CrewBot::Envoy => SpriteSource {
            name: "Envoy",
            rows: [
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
            joy: &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
        },
        CrewBot::Vanguard => SpriteSource {
            name: "Vanguard",
            rows: [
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
            joy: &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
        },
        CrewBot::Nova => SpriteSource {
            name: "Nova",
            rows: [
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
            joy: &[
                (3, 5),
                (4, 5),
                (2, 6),
                (5, 6),
                (12, 5),
                (11, 5),
                (13, 6),
                (10, 6),
            ],
        },
        CrewBot::Sentinel => SpriteSource {
            name: "Sentinel",
            rows: [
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
            joy: &[
                (3, 7),
                (4, 7),
                (2, 8),
                (5, 8),
                (12, 7),
                (11, 7),
                (13, 8),
                (10, 8),
            ],
        },
        CrewBot::Orbit => SpriteSource {
            name: "Orbit",
            rows: [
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
            joy: &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
        },
        CrewBot::Spark => SpriteSource {
            name: "Spark",
            rows: [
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
            joy: &[(5, 8), (4, 9), (6, 9), (10, 8), (11, 9), (9, 9)],
        },
        CrewBot::Forge => SpriteSource {
            name: "Forge",
            rows: [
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
            joy: &[
                (4, 7),
                (5, 7),
                (3, 8),
                (6, 8),
                (11, 7),
                (10, 7),
                (12, 8),
                (9, 8),
            ],
        },
        CrewBot::Astro => SpriteSource {
            name: "Astro",
            rows: [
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
            joy: &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
        },
        CrewBot::Cipher => SpriteSource {
            name: "Cipher",
            rows: [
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
            joy: &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
        },
        CrewBot::Prism => SpriteSource {
            name: "Prism",
            rows: [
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
            joy: &[
                (4, 10),
                (5, 10),
                (3, 11),
                (6, 11),
                (11, 10),
                (10, 10),
                (12, 11),
                (9, 11),
            ],
        },
        CrewBot::Bolt => SpriteSource {
            name: "Bolt",
            rows: [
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
            joy: &[(6, 7), (7, 7), (5, 8), (9, 7), (8, 7), (10, 8)],
        },
        CrewBot::Atlas => SpriteSource {
            name: "Atlas",
            rows: [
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
            joy: &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
        },
        CrewBot::Spectre => SpriteSource {
            name: "Spectre",
            rows: [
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
            joy: &[(4, 6), (3, 7), (5, 7), (11, 6), (12, 7), (10, 7)],
        },
        CrewBot::Echo => SpriteSource {
            name: "Echo",
            rows: [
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
            joy: &[(6, 7), (5, 8), (7, 8), (9, 7), (10, 8), (8, 8)],
        },
        CrewBot::Pixel => SpriteSource {
            name: "Pixel",
            rows: [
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
            joy: &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
        },
        CrewBot::Titan => SpriteSource {
            name: "Titan",
            rows: [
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
            joy: &[
                (3, 7),
                (4, 7),
                (2, 8),
                (5, 8),
                (12, 7),
                (11, 7),
                (13, 8),
                (10, 8),
            ],
        },
        CrewBot::Gizmo => SpriteSource {
            name: "Gizmo",
            rows: [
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
            joy: &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
        },
        CrewBot::Flux => SpriteSource {
            name: "Flux",
            rows: [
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
            joy: &[
                (3, 3),
                (4, 3),
                (2, 4),
                (5, 4),
                (12, 3),
                (11, 3),
                (13, 4),
                (10, 4),
            ],
        },
        CrewBot::Zenith => SpriteSource {
            name: "Zenith",
            rows: [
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
            joy: &[(4, 8), (3, 9), (5, 9), (11, 8), (12, 9), (10, 9)],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_sprites() -> impl Iterator<Item = &'static RobotSprite> {
        std::iter::once(roger_sprite()).chain(CrewBot::ORDER.map(CrewBot::sprite))
    }

    #[test]
    fn every_robot_has_a_valid_16x16_sprite() {
        for sprite in all_sprites() {
            assert!(!sprite.name.is_empty());
            assert!(
                sprite.rows.iter().all(|row| row.len() == 16),
                "{}",
                sprite.name
            );
            assert!(sprite.runs.len() > 10);
            assert!(sprite.silhouette.len() > 6);
            for (run, _) in &sprite.runs {
                assert!(run.width > 0 && run.x + run.width <= 16 && run.y < 16);
            }
            assert!(sprite.joy.iter().all(|(x, y)| *x < 16 && *y < 16));
        }
    }

    #[test]
    fn bots_and_palettes_are_found_by_id() {
        for bot in CrewBot::ORDER {
            assert_eq!(CrewBot::from_id(bot.id()), Some(bot));
            assert_eq!(bot.name().to_lowercase(), bot.id());
        }
        for palette in CrewPalette::ORDER {
            assert_eq!(CrewPalette::from_id(palette.id()), Some(palette));
            let accent = palette.colors().accent.to_uppercase();
            assert_eq!(CrewPalette::from_accent(&accent), Some(palette));
        }
        assert_eq!(CrewBot::from_id("roger"), None);
    }

    #[test]
    fn runs_merge_contiguous_cells_of_the_same_ink() {
        use SpriteInk::*;
        let rows = ["..BBB..HH..", ".VMMV......"];
        let run = |x, y, width| SpriteRun { x, y, width };
        assert_eq!(
            ink_runs(&rows),
            [
                (run(2, 0, 3), Body),
                (run(7, 0, 2), Highlight),
                (run(1, 1, 1), Visor),
                (run(2, 1, 2), Shade),
                (run(4, 1, 1), Visor),
            ]
        );
        assert_eq!(
            silhouette_runs(&rows),
            [run(2, 0, 3), run(7, 0, 2), run(1, 1, 4)]
        );
    }

    #[test]
    fn sprites_are_centred_vertically_in_their_view() {
        assert_eq!(roger_sprite().view_y, 0.0);
        assert_eq!(CrewBot::Atlas.sprite().view_y, 1.0);
        for sprite in all_sprites() {
            let top = f32::from(sprite.silhouette[0].y);
            let bottom = f32::from(sprite.silhouette.last().unwrap().y) + 1.0;
            assert_eq!(
                top - sprite.view_y,
                sprite.view_y + 16.0 - bottom,
                "{}",
                sprite.name
            );
        }
    }

    fn resolve(ids: &[&str]) -> CrewIdentities {
        resolve_crew_identities(ids, &CrewIdentities::new())
    }

    #[test]
    fn assigns_the_same_distinct_robots_as_the_typescript_app() {
        use CrewBot::*;
        use CrewPalette::*;
        let ids = ["t1", "t2", "t3", "t4", "t5", "t6"];
        let identities = resolve(&ids);
        assert_eq!(
            ids.map(|id| (identities[id].bot, identities[id].palette)),
            [
                (Bolt, Indigo),
                (Titan, Emerald),
                (Astro, Coral),
                (Spark, Lime),
                (Gizmo, Sky),
                (Nova, Teal),
            ]
        );
        let multibyte = resolve(&["otask_é😀"])["otask_é😀"];
        assert_eq!((multibyte.bot, multibyte.palette), (Astro, Tangerine));
    }

    #[test]
    fn keeps_identities_when_threads_spawn_or_finish() {
        let initial = resolve(&["task-a", "task-b"]);
        let spawned = resolve_crew_identities(&["task-a", "task-b", "task-c"], &initial);
        assert_eq!(spawned["task-a"], initial["task-a"]);
        assert_eq!(spawned["task-b"], initial["task-b"]);
        assert_ne!(spawned["task-c"].bot, initial["task-a"].bot);
        assert_ne!(spawned["task-c"].bot, initial["task-b"].bot);

        let retired = resolve_crew_identities(&["task-b", "task-c"], &spawned);
        assert_eq!(retired["task-b"], spawned["task-b"]);
        assert_eq!(retired["task-c"], spawned["task-c"]);
        assert!(!retired.contains_key("task-a"));
    }

    #[test]
    fn handles_more_threads_than_there_are_bots_and_palettes() {
        let ids: Vec<String> = (0..25).map(|index| format!("task-{index}")).collect();
        let identities = resolve(&ids.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(identities.len(), 25);
        let bots: HashSet<_> = identities.values().map(|identity| identity.bot).collect();
        assert_eq!(bots.len(), CrewBot::ORDER.len());
        for identity in identities.values() {
            let hex = identity.accent().strip_prefix('#').unwrap();
            assert!(hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn places_one_to_three_threads_evenly_on_a_single_clockwise_ring() {
        assert!(compute_orbit_layout(0).is_empty());
        let three = compute_orbit_layout(3);
        assert_eq!(three.len(), 3);
        assert!(three.iter().all(|slot| {
            slot.ring == OrbitRing::Inner && slot.radius == INNER_RADIUS_SINGLE && slot.clockwise
        }));
        assert_eq!(three[1].start_angle - three[0].start_angle, 120.0);
        assert_eq!(three[2].start_angle - three[1].start_angle, 120.0);
    }

    #[test]
    fn splits_four_or_more_threads_across_two_opposite_rings() {
        let five = compute_orbit_layout(5);
        let (inner, outer) = five.split_at(3);
        assert!(inner.iter().all(|slot| {
            slot.ring == OrbitRing::Inner && slot.radius == INNER_RADIUS_DUAL && slot.clockwise
        }));
        assert!(outer.iter().all(|slot| {
            slot.ring == OrbitRing::Outer && slot.radius == OUTER_RADIUS_DUAL && !slot.clockwise
        }));
        assert_eq!(outer[1].start_angle - outer[0].start_angle, 180.0);
    }

    #[test]
    fn trail_ends_at_the_top_and_follows_behind_the_direction_of_travel() {
        let clockwise = compute_trail_arc(INNER_RADIUS_SINGLE, true, STAGE_CENTER);
        assert_eq!(clockwise.start, Point::new(107.8, 84.9));
        assert_eq!(
            clockwise.end,
            Point::new(STAGE_CENTER, STAGE_CENTER - INNER_RADIUS_SINGLE)
        );
        let counter = compute_trail_arc(OUTER_RADIUS_DUAL, false, STAGE_CENTER);
        assert_eq!(counter.start, Point::new(208.5, 45.9));
        assert_eq!(
            counter.end,
            Point::new(STAGE_CENTER, STAGE_CENTER - OUTER_RADIUS_DUAL)
        );
        assert!(clockwise.clockwise && !counter.clockwise);
    }
}
