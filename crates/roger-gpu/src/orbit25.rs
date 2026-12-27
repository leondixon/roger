use crate::robot_faces::{
    crew_face_palette, emit_orbit_crew_bot, emit_orbit_roger, RobotFaceState,
};
use crate::sprites::{ROGER_GOLD, ROGER_VISOR};
use crate::QuadInstance;
use roger_core::{
    compute_orbit_scene, lap_point_for, Color, OrbitBotGeom, OrbitMood, OrbitPlanetGeom, OrbitPose,
    OrbitSceneParams, OrbitSign, Rect, ORBIT_EDGE, ORBIT_TILT, PLANET_STYLE_COUNT, ROBOT_TICK_MS,
    ROGER_NOD_TICKS, ROGER_PIXEL,
};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::OnceLock;

const FLOOR_REACH: f32 = 1.20;
const LIGHT_BUCKETS: f32 = 720.0;
const DIMMED: f32 = 0.68;
const MAX_SPARKS: usize = 400;

const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

const NIGHT: Color = rgb8(0x0b, 0x0c, 0x14);
const LAMP: Color = rgb8(0xff, 0xdf, 0x94);
const LAMP_ARR: [f32; 4] = [
    0xff as f32 / 255.0,
    0xdf as f32 / 255.0,
    0x94 as f32 / 255.0,
    1.0,
];
const CLOUD: Color = rgb8(0xe8, 0xf1, 0xff);

const GIANT_BANDS: [usize; 17] = [0, 1, 4, 4, 0, 2, 4, 0, 5, 1, 0, 4, 5, 0, 2, 1, 0];
const CANDY_BANDS: [usize; 6] = [0, 0, 4, 1, 1, 4];

const ROCK_ROWS: [&[&str]; 4] = [
    &[".BB.", "BHBB", "BBBM", ".MM."],
    &[".BB", "BBM", ".M."],
    &["BB", "BM"],
    &[".BBB.", "BHHBB", "BBBBM", "BBMMM", ".MMM."],
];

const SIGN_REPLY: [&str; 9] = [
    ".BBBBBBBBB.",
    "BBBBBBBBBBB",
    "BBVBBVBBVBB",
    "BBVBBVBBVBB",
    "BBBBBBBBBBB",
    ".BBBBBBBBB.",
    "..BBB......",
    "..BB.......",
    "..B........",
];

const SIGN_DECISION: [&str; 10] = [
    ".BBBBBB.",
    "BBBBBBBB",
    "BB....BB",
    "......BB",
    "....BBBB",
    "...BBBB.",
    "...BB...",
    "........",
    "...BB...",
    "...BB...",
];

const SIGN_PLAN: [&str; 11] = [
    "BBBBBBB..",
    "BHHHHBB..",
    "BHHHHBBB.",
    "BHHHHHHB.",
    "BHVVVVHB.",
    "BHHHHHHB.",
    "BHVVVVHB.",
    "BHHHHHHB.",
    "BHVVVHHB.",
    "BHHHHHHB.",
    "BBBBBBBB.",
];

const SIGN_PERMISSION: [&str; 8] = [
    "..BBBB..",
    ".BB..BB.",
    ".BB..BB.",
    "BBBBBBBB",
    "BBBVVBBB",
    "BBBVVBBB",
    "BBBVVBBB",
    "BBBBBBBB",
];

const SIGN_REVIEW: [&str; 14] = [
    "MBBBBBBBBBBB",
    "MBBBBBBBBHBB",
    "MBBBBBBBHHBB",
    "MBBHBBBHHBBB",
    "MBBHHBHHBBBB",
    "MBBBHHHBBBBB",
    "MBBBBHBBBBBB",
    "MBBBBBBBBBBB",
    "M...........",
    "M...........",
    "M...........",
    "M...........",
    "M...........",
    "M...........",
];

#[derive(Clone, Copy)]
enum Surface {
    Forge,
    Land,
    Giant,
    Ice,
    Candy,
}

#[derive(Clone, Copy)]
enum GearKind {
    Mast,
    Hut,
    Tree,
    Twin,
    Dome,
}

struct PlanetSpec {
    surface: Surface,
    radius: i32,
    palette: [Color; 7],
    gear: &'static [(GearKind, f32)],
    ringed: bool,
}

const PLANET_SPECS: [PlanetSpec; PLANET_STYLE_COUNT] = [
    PlanetSpec {
        surface: Surface::Forge,
        radius: 11,
        palette: [
            rgb8(0xbc, 0x5c, 0x15),
            rgb8(0x7d, 0x3a, 0x12),
            rgb8(0xff, 0xb4, 0x5e),
            ROGER_VISOR,
            rgb8(0xbc, 0x5c, 0x15),
            rgb8(0x7d, 0x3a, 0x12),
            CLOUD,
        ],
        gear: &[(GearKind::Mast, 0.62), (GearKind::Hut, 1.02)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Land,
        radius: 15,
        palette: [
            rgb8(0x3f, 0xb9, 0x50),
            rgb8(0x26, 0x7a, 0x34),
            rgb8(0xa7, 0xf3, 0xb5),
            ROGER_VISOR,
            rgb8(0x60, 0xa5, 0xfa),
            rgb8(0x2c, 0x68, 0xb8),
            CLOUD,
        ],
        gear: &[
            (GearKind::Tree, 0.42),
            (GearKind::Hut, 0.74),
            (GearKind::Tree, 1.08),
        ],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Giant,
        radius: 15,
        palette: [
            rgb8(0x7f, 0x8a, 0xf2),
            rgb8(0x51, 0x5b, 0xc4),
            rgb8(0xcf, 0xd4, 0xff),
            ROGER_VISOR,
            rgb8(0xa7, 0x8b, 0xfa),
            rgb8(0x6f, 0x4e, 0xc9),
            CLOUD,
        ],
        gear: &[(GearKind::Twin, 0.0)],
        ringed: true,
    },
    PlanetSpec {
        surface: Surface::Ice,
        radius: 12,
        palette: [
            rgb8(0x22, 0xd3, 0xee),
            rgb8(0x0e, 0x8e, 0xa3),
            rgb8(0xb4, 0xf5, 0xff),
            ROGER_VISOR,
            rgb8(0x60, 0xd9, 0xee),
            rgb8(0x0e, 0x8e, 0xa3),
            CLOUD,
        ],
        gear: &[(GearKind::Dome, 0.5), (GearKind::Mast, 1.0)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Candy,
        radius: 11,
        palette: [
            rgb8(0xf4, 0x72, 0xb6),
            rgb8(0xb5, 0x3f, 0x7d),
            rgb8(0xfb, 0xcf, 0xe8),
            ROGER_VISOR,
            rgb8(0xf9, 0xa8, 0xd4),
            rgb8(0xb5, 0x3f, 0x7d),
            CLOUD,
        ],
        gear: &[(GearKind::Tree, 0.55), (GearKind::Dome, 1.05)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Forge,
        radius: 12,
        palette: [
            rgb8(0xb8, 0x3c, 0x3c),
            rgb8(0x7a, 0x26, 0x26),
            rgb8(0xfe, 0xca, 0xca),
            ROGER_VISOR,
            rgb8(0xb8, 0x3c, 0x3c),
            rgb8(0x7a, 0x26, 0x26),
            CLOUD,
        ],
        gear: &[(GearKind::Hut, 0.5), (GearKind::Mast, 0.95)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Land,
        radius: 13,
        palette: [
            rgb8(0xa3, 0xe6, 0x35),
            rgb8(0x62, 0x94, 0x16),
            rgb8(0xe0, 0xf9, 0xb5),
            ROGER_VISOR,
            rgb8(0x2d, 0xd4, 0xbf),
            rgb8(0x0f, 0x8c, 0x7d),
            CLOUD,
        ],
        gear: &[(GearKind::Hut, 0.45), (GearKind::Tree, 0.8)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Giant,
        radius: 13,
        palette: [
            rgb8(0xfb, 0x92, 0x3c),
            rgb8(0xbc, 0x5c, 0x15),
            rgb8(0xfe, 0xd7, 0xaa),
            ROGER_VISOR,
            rgb8(0xea, 0xd2, 0x92),
            rgb8(0xd4, 0x9a, 0x24),
            CLOUD,
        ],
        gear: &[(GearKind::Twin, 0.0)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Ice,
        radius: 11,
        palette: [
            rgb8(0xa7, 0x8b, 0xfa),
            rgb8(0x6f, 0x4e, 0xc9),
            rgb8(0xe4, 0xd8, 0xff),
            ROGER_VISOR,
            rgb8(0xc4, 0xb5, 0xfd),
            rgb8(0x6f, 0x4e, 0xc9),
            CLOUD,
        ],
        gear: &[(GearKind::Mast, 0.45), (GearKind::Dome, 0.95)],
        ringed: false,
    },
    PlanetSpec {
        surface: Surface::Candy,
        radius: 12,
        palette: [
            rgb8(0x2d, 0xd4, 0xbf),
            rgb8(0x0f, 0x8c, 0x7d),
            rgb8(0xb5, 0xf5, 0xec),
            ROGER_VISOR,
            rgb8(0x7e, 0xe8, 0xdc),
            rgb8(0x0f, 0x8c, 0x7d),
            CLOUD,
        ],
        gear: &[(GearKind::Dome, 0.5), (GearKind::Tree, 1.0)],
        ringed: false,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct BackdropKey {
    clip: [u32; 4],
    bounds: [u32; 4],
    side_inset_bits: u32,
    lifted_chrome: bool,
    scale_bits: u32,
    dark_mode: bool,
    is_quiet_light: bool,
    is_card_open: bool,
    high_res: bool,
}

#[derive(Clone, Copy)]
struct StarConst {
    fx: f32,
    fy: f32,
    layer: usize,
    tone: f32,
}

#[derive(Clone, Copy)]
struct DiscRow {
    y_off: i16,
    start: u16,
    end: u16,
}

#[derive(Clone, Copy)]
struct DiscPixel {
    x: i16,
    x_off: i16,
    xf: f32,
    yf: f32,
    grain: f32,
    inner_for_lamp: bool,
    cloud_lat_ok: bool,
}

#[derive(Clone, Copy)]
struct SurfacePixel {
    base_idx: u8,
    lamp_val: f32,
}

#[derive(Clone, Copy)]
struct RunRow {
    y: i16,
    start: u16,
    end: u16,
}

#[derive(Clone, Copy)]
struct PixelRun {
    x_start: i16,
    x_end: i16,
    color: [f32; 4],
}

struct BakedGrid {
    rows: Vec<RunRow>,
    runs: Vec<PixelRun>,
}

struct PlanetCache {
    disc_rows: Vec<DiscRow>,
    disc_pixels: Vec<DiscPixel>,
    shaded_palette: [[[f32; 4]; 4]; 8],
    surface_key: Option<(i32, i32)>,
    surface_pixels: Vec<SurfacePixel>,
    runs_key: Option<(i32, i32, i16, u8)>,
    baked_body: BakedGrid,
    ring_back: Option<BakedGrid>,
    ring_front: Option<BakedGrid>,
}

#[derive(Clone, Copy)]
struct RockConst {
    base_angle: f32,
    ring: f32,
    y_jitter: f32,
    pixel_mul: f32,
    kind: usize,
}

#[derive(Clone, Copy)]
struct SimSpark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
    size: f32,
    color: Color,
    gravity: f32,
}

#[derive(Clone, Copy)]
struct PrevBotState {
    is_forging: bool,
    is_flying: bool,
    going_home: bool,
    palette_idx: u8,
    x: f32,
    y: f32,
}

struct SparkRng(u32);

impl SparkRng {
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x as f32 / u32::MAX as f32
    }
}

pub struct Orbit25Cache {
    backdrop_key: Option<BackdropKey>,
    backdrop_version: u64,
    backdrop_pre_twinkle: Vec<QuadInstance>,
    floor_quads: Vec<QuadInstance>,
    stars: [StarConst; 150],
    planets: [PlanetCache; PLANET_STYLE_COUNT],
    rocks_large: [RockConst; 64],
    rocks_small: [RockConst; 18],
    items: Vec<DepthItem>,
    last_time_sec: Option<f32>,
    sim_sparks: Vec<SimSpark>,
    bot_timers: HashMap<u64, f32>,
    prev_bots: HashMap<u64, PrevBotState>,
    roger_flare: f32,
    rng: SparkRng,
}

impl Default for Orbit25Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl Orbit25Cache {
    pub fn new() -> Self {
        Self {
            backdrop_key: None,
            backdrop_version: 0,
            backdrop_pre_twinkle: Vec::with_capacity(8192),
            floor_quads: Vec::with_capacity(16384),
            stars: build_star_consts(),
            planets: std::array::from_fn(|i| PlanetCache::new(&PLANET_SPECS[i])),
            rocks_large: build_rock_consts::<64>(),
            rocks_small: build_rock_consts::<18>(),
            items: Vec::with_capacity(192),
            last_time_sec: None,
            sim_sparks: Vec::with_capacity(MAX_SPARKS),
            bot_timers: HashMap::new(),
            prev_bots: HashMap::new(),
            roger_flare: 0.0,
            rng: SparkRng(0x9e37_79b9),
        }
    }

    pub fn backdrop_version(&self) -> u64 {
        self.backdrop_version
    }

    pub fn backdrop_quads(&self) -> (&[QuadInstance], &[QuadInstance]) {
        (&self.backdrop_pre_twinkle, &self.floor_quads)
    }

    fn burst(&mut self, x: f32, y: f32, colors: &[Color], count: usize, speed: f32) {
        if colors.is_empty() {
            return;
        }
        for i in 0..count {
            let angle = self.rng.next_f32() * TAU;
            let v = speed * (14.0 + self.rng.next_f32() * 34.0);
            let life = 0.6 + self.rng.next_f32() * 0.7;
            let size = if self.rng.next_f32() < 0.4 { 2.0 } else { 1.0 };
            self.sim_sparks.push(SimSpark {
                x,
                y,
                vx: angle.cos() * v,
                vy: angle.sin() * v - speed * 10.0,
                age: 0.0,
                life,
                size,
                color: colors[i % colors.len()],
                gravity: 30.0,
            });
        }
    }

    fn weld(&mut self, x: f32, y: f32, unit: f32) {
        let ox = (self.rng.next_f32() - 0.5) * 26.0 * unit;
        let oy = (self.rng.next_f32() - 0.5) * 20.0 * unit;
        let color = if self.rng.next_f32() < 0.5 {
            rgb8(0xff, 0xb8, 0x40)
        } else {
            rgb8(0x5c, 0xcf, 0xff)
        };
        self.burst(x + ox, y + oy, &[color], 1, 0.9);
    }

    fn step_sparks(
        &mut self,
        time_sec: f32,
        stage: &roger_core::OrbitStageGeom,
        bots: &[OrbitBotGeom],
        params: &OrbitSceneParams,
        light: bool,
    ) {
        if params.is_still {
            self.sim_sparks.clear();
            self.roger_flare = 0.0;
            self.last_time_sec = Some(time_sec);
            return;
        }
        let dt = match self.last_time_sec {
            Some(prev) if time_sec > prev => (time_sec - prev).min(0.05),
            _ => 0.0,
        };
        self.last_time_sec = Some(time_sec);
        if dt <= 0.0 {
            return;
        }

        self.roger_flare *= (-dt * 1.6).exp();
        for s in &mut self.sim_sparks {
            s.age += dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.vy += s.gravity * dt;
        }
        self.sim_sparks.retain(|s| s.age < s.life);

        let mut seen = HashMap::with_capacity(bots.len());
        for bot in bots {
            let key = ((bot.bot_idx as u64) << 40)
                | ((bot.palette_idx as u64) << 32)
                | (bot.phase.to_bits() as u64);
            let pal = crew_face_palette(bot.palette_idx);
            if let Some(prev) = self.prev_bots.get(&key).copied() {
                if prev.is_forging && !bot.is_forging {
                    self.roger_flare = 1.0;
                    self.burst(bot.x, bot.y, &[rgb8(0xff, 0xcf, 0x66), pal.b], 26, 2.0);
                }
                if prev.is_flying && !bot.is_flying && !bot.going_home && bot.sign == Some(OrbitSign::Review) {
                    self.burst(
                        bot.x,
                        bot.y,
                        &[rgb8(0x7f, 0x8a, 0xf2), rgb8(0xff, 0xd9, 0x73), pal.b],
                        60,
                        2.6,
                    );
                }
            }

            if bot.is_forging && self.rng.next_f32() < dt * 36.0 {
                self.weld(stage.center_x, stage.center_y - 54.0 * stage.unit, stage.unit);
            }
            if bot.is_flying {
                let col = if self.rng.next_f32() < 0.5 {
                    pal.b
                } else {
                    rgb8(0xff, 0xb8, 0x4d)
                };
                self.sim_sparks.push(SimSpark {
                    x: bot.x,
                    y: bot.y,
                    vx: (self.rng.next_f32() - 0.5) * 14.0,
                    vy: (self.rng.next_f32() - 0.5) * 14.0,
                    age: 0.0,
                    life: 0.6,
                    size: 2.0,
                    color: col,
                    gravity: 0.0,
                });
            }

            let settled = !bot.is_forging && !bot.is_flying && !bot.going_home;
            if settled && !params.is_quiet_light {
                let is_working = bot.pose == OrbitPose::Orbit;
                let is_failed = bot.mood == OrbitMood::Failed;
                if is_working || is_failed {
                    let timer = self.bot_timers.entry(key).or_insert(0.0);
                    *timer -= dt;
                    if *timer <= 0.0 {
                        if is_working {
                            *timer = 1.4 + self.rng.next_f32() * 1.6;
                            if bot.host_dim <= 0.1 {
                                self.sim_sparks.push(SimSpark {
                                    x: bot.x,
                                    y: bot.y,
                                    vx: (bot.host_x - bot.x) * 1.24,
                                    vy: (bot.host_y - bot.y) * 1.24,
                                    age: 0.0,
                                    life: 0.5,
                                    size: 1.0,
                                    color: pal.h,
                                    gravity: 0.0,
                                });
                            }
                        } else {
                            *timer = 0.4;
                            let ox = (self.rng.next_f32() - 0.5) * 8.0;
                            let smoke = if light {
                                rgb8(0x8b, 0x91, 0xa1)
                            } else {
                                rgb8(0x5c, 0x5f, 0x68)
                            };
                            self.sim_sparks.push(SimSpark {
                                x: bot.x + ox,
                                y: bot.y - 8.0 * bot.pixel,
                                vx: (self.rng.next_f32() - 0.5) * 7.0,
                                vy: -16.0 * bot.scale,
                                age: 0.0,
                                life: 1.4,
                                size: 2.0,
                                color: smoke,
                                gravity: -3.0,
                            });
                        }
                    }
                }
            }

            seen.insert(
                key,
                PrevBotState {
                    is_forging: bot.is_forging,
                    is_flying: bot.is_flying,
                    going_home: bot.going_home,
                    palette_idx: bot.palette_idx,
                    x: bot.x,
                    y: bot.y,
                },
            );
        }

        let gone: Vec<PrevBotState> = self
            .prev_bots
            .iter()
            .filter(|(k, _)| !seen.contains_key(k))
            .map(|(_, prev)| *prev)
            .collect();
        for prev in gone {
            let pal = crew_face_palette(prev.palette_idx);
            if prev.going_home {
                self.roger_flare = 1.0;
                self.burst(
                    stage.center_x,
                    stage.center_y,
                    &[rgb8(0xea, 0xd2, 0x92), pal.b],
                    50,
                    2.6,
                );
            } else {
                self.burst(prev.x, prev.y, &[pal.b, pal.m], 30, 1.6);
            }
        }
        self.prev_bots = seen;
        self.bot_timers.retain(|k, _| self.prev_bots.contains_key(k));

        if params.forging && self.rng.next_f32() < dt * 14.0 {
            self.weld(stage.center_x, stage.center_y - 50.0 * stage.unit, stage.unit);
        }

        if self.sim_sparks.len() > MAX_SPARKS {
            let drain = self.sim_sparks.len() - MAX_SPARKS;
            self.sim_sparks.drain(0..drain);
        }
    }
}

fn build_star_consts() -> [StarConst; 150] {
    std::array::from_fn(|i| {
        let iu = i as u32;
        let h1 = hash_u32(iu.wrapping_mul(73856093) ^ 0x9e3779b9);
        let h2 = hash_u32(iu.wrapping_mul(19349663) ^ 0x85ebca6b);
        let h3 = hash_u32(iu.wrapping_mul(83492791) ^ 0xc2b2ae35);
        StarConst {
            fx: h1 as f32 / u32::MAX as f32,
            fy: h2 as f32 / u32::MAX as f32,
            layer: (h3 % 3) as usize,
            tone: h3 as f32 / u32::MAX as f32,
        }
    })
}

impl PlanetCache {
    fn new(spec: &PlanetSpec) -> Self {
        let r = spec.radius;
        let rf = r as f32;
        let max_dist = rf + 0.35;
        let mut disc_rows = Vec::with_capacity((r * 2 + 1) as usize);
        let mut disc_pixels = Vec::with_capacity(((r * 2 + 1) * (r * 2 + 1)) as usize);

        for y in -r..=r {
            let yf = y as f32;
            let start = disc_pixels.len() as u16;
            for x in -r..=r {
                let xf = x as f32;
                let dist = xf.hypot(yf);
                if dist <= max_dist {
                    disc_pixels.push(DiscPixel {
                        x: x as i16,
                        x_off: (x + r) as i16,
                        xf,
                        yf,
                        grain: dither(x + r, y + r),
                        inner_for_lamp: dist < rf - 1.0,
                        cloud_lat_ok: matches!(spec.surface, Surface::Land)
                            && yf.abs() < rf * 0.72,
                    });
                }
            }
            let end = disc_pixels.len() as u16;
            if end > start {
                disc_rows.push(DiscRow {
                    y_off: (y + r) as i16,
                    start,
                    end,
                });
            }
        }

        let mut base_colors = [CLOUD; 8];
        base_colors[..7].copy_from_slice(&spec.palette);
        let shaded_palette = std::array::from_fn(|idx| {
            let base = base_colors[idx];
            [
                base.to_array(),
                mix_color(base, Color::WHITE, 0.42).to_array(),
                mix_color(base, NIGHT, 0.34).to_array(),
                mix_color(base, NIGHT, 0.62).to_array(),
            ]
        });

        let (ring_back, ring_front) = if spec.ringed {
            (
                Some(bake_planet_ring(spec, false)),
                Some(bake_planet_ring(spec, true)),
            )
        } else {
            (None, None)
        };

        let pixel_count = disc_pixels.len();
        Self {
            disc_rows,
            disc_pixels,
            shaded_palette,
            surface_key: None,
            surface_pixels: vec![
                SurfacePixel {
                    base_idx: 0,
                    lamp_val: 1.0,
                };
                pixel_count
            ],
            runs_key: None,
            baked_body: BakedGrid {
                rows: Vec::with_capacity((r * 2 + 1) as usize),
                runs: Vec::with_capacity(pixel_count / 2 + 32),
            },
            ring_back,
            ring_front,
        }
    }

    fn ensure_baked(
        &mut self,
        spec: &PlanetSpec,
        slide: i32,
        cloud_slide: i32,
        light_bucket: i16,
        lamps: u8,
    ) {
        let eff_cloud = if matches!(spec.surface, Surface::Land) {
            cloud_slide
        } else {
            0
        };
        let key = (slide, eff_cloud, light_bucket, lamps);
        if self.runs_key == Some(key) {
            return;
        }

        let rf = spec.radius as f32;
        if self.surface_key != Some((slide, eff_cloud)) {
            for (dp, sp) in self.disc_pixels.iter().zip(self.surface_pixels.iter_mut()) {
                let x = i32::from(dp.x);
                let y = dp.yf as i32;
                let is_cloud = dp.cloud_lat_ok
                    && smooth_noise((x + eff_cloud) as f32 * 0.17, dp.yf * 0.62, 21.0) > 0.70;
                let base_idx = if is_cloud {
                    7
                } else {
                    surface_ink(spec.surface, x + slide, y, rf) as u8
                };
                let lamp_val = if !is_cloud && dp.inner_for_lamp {
                    noise_at((x + slide) as f32, dp.yf, 5.0)
                } else {
                    1.0
                };
                *sp = SurfacePixel { base_idx, lamp_val };
            }
            self.surface_key = Some((slide, eff_cloud));
        }

        let lamp_threshold = f32::from(lamps) * 0.022;
        let angle = f32::from(light_bucket) * (TAU / LIGHT_BUCKETS);
        let (ly, lx) = angle.sin_cos();
        let rf_inv = 1.0 / rf;
        let lx17 = lx * 1.7;
        let ly17 = ly * 1.7;
        let rim_r_sq = (rf + 0.2) * (rf + 0.2);

        self.baked_body.rows.clear();
        self.baked_body.runs.clear();

        for row in &self.disc_rows {
            let run_start = self.baked_body.runs.len() as u16;
            let s = usize::from(row.start);
            let e = usize::from(row.end);
            let mut cur_x_start = 0i16;
            let mut cur_x_end = 0i16;
            let mut cur_color = [0.0f32; 4];
            let mut has_run = false;

            for i in s..e {
                let dp = &self.disc_pixels[i];
                let sp = &self.surface_pixels[i];
                let day = (dp.xf * lx + dp.yf * ly) * rf_inv;
                let col = if lamp_threshold > 0.0 && sp.lamp_val < lamp_threshold && day < 0.10 {
                    LAMP_ARR
                } else {
                    let shade = if day > 0.45 {
                        let rx = dp.xf + lx17;
                        let ry = dp.yf + ly17;
                        if rx * rx + ry * ry > rim_r_sq {
                            1
                        } else {
                            0
                        }
                    } else if day < -0.42 - dp.grain * 0.16 {
                        3
                    } else if day < 0.02 - dp.grain * 0.30 {
                        2
                    } else {
                        0
                    };
                    self.shaded_palette[usize::from(sp.base_idx)][shade]
                };

                if has_run && cur_x_end == dp.x_off && cur_color == col {
                    cur_x_end = dp.x_off + 1;
                } else {
                    if has_run {
                        self.baked_body.runs.push(PixelRun {
                            x_start: cur_x_start,
                            x_end: cur_x_end,
                            color: cur_color,
                        });
                    }
                    cur_x_start = dp.x_off;
                    cur_x_end = dp.x_off + 1;
                    cur_color = col;
                    has_run = true;
                }
            }

            if has_run {
                self.baked_body.runs.push(PixelRun {
                    x_start: cur_x_start,
                    x_end: cur_x_end,
                    color: cur_color,
                });
            }

            let run_end = self.baked_body.runs.len() as u16;
            if run_end > run_start {
                self.baked_body.rows.push(RunRow {
                    y: row.y_off,
                    start: run_start,
                    end: run_end,
                });
            }
        }

        self.runs_key = Some(key);
    }
}

fn build_rock_consts<const N: usize>() -> [RockConst; N] {
    std::array::from_fn(|i| {
        let h1 = hash_u32((i as u32).wrapping_mul(2654435761) ^ 0x517cc1b7);
        let h2 = hash_u32((i as u32).wrapping_mul(2246822519) ^ 0x9e3779b9);
        let h3 = hash_u32((i as u32).wrapping_mul(3266489917) ^ 0x85ebca6b);
        let f1 = h1 as f32 / u32::MAX as f32;
        let f2 = h2 as f32 / u32::MAX as f32;
        let f3 = h3 as f32 / u32::MAX as f32;
        RockConst {
            base_angle: (i as f32 / N as f32) * TAU + f1 * 0.09,
            ring: ORBIT_EDGE + f2 * 0.13,
            y_jitter: (f3 - 0.5) * 8.0,
            pixel_mul: (0.8 + f1 * 0.5) * 2.3,
            kind: (f2.powf(1.6) * 4.0).floor().min(3.0) as usize,
        }
    })
}

fn bake_planet_ring(spec: &PlanetSpec, front: bool) -> BakedGrid {
    let r = spec.radius;
    let rf = r as f32;
    let reach = r + 20;
    let y_span = 14;
    let mut rows = Vec::with_capacity((y_span * 2 + 1) as usize);
    let mut runs = Vec::with_capacity(192);

    for y in -y_span..=y_span {
        let run_start = runs.len() as u16;
        let mut x = -reach;
        while x <= reach {
            let Some(col) = ring_pixel_color(spec, x, y, rf, reach as f32, front) else {
                x += 1;
                continue;
            };
            let start = x;
            x += 1;
            while x <= reach && ring_pixel_color(spec, x, y, rf, reach as f32, front) == Some(col) {
                x += 1;
            }
            runs.push(PixelRun {
                x_start: start as i16,
                x_end: x as i16,
                color: col.to_array(),
            });
        }
        let run_end = runs.len() as u16;
        if run_end > run_start {
            rows.push(RunRow {
                y: y as i16,
                start: run_start,
                end: run_end,
            });
        }
    }

    BakedGrid { rows, runs }
}

fn shadow_grid() -> &'static BakedGrid {
    static GRID: OnceLock<BakedGrid> = OnceLock::new();
    GRID.get_or_init(|| {
        let mut rows = Vec::with_capacity(10);
        let mut runs = Vec::with_capacity(32);
        let shadow_rgb = rgb8(0x03, 0x04, 0x09);
        let band_alpha = |x: i32, y: i32| -> Option<f32> {
            let dx = (x as f32 - 13.5) / 14.0;
            let dy = (y as f32 - 4.5) / 5.0;
            let d = dx.hypot(dy);
            if d >= 1.0 {
                None
            } else if d < 0.5 {
                Some(0.62)
            } else if d < 0.76 {
                Some(0.42)
            } else {
                Some(0.20)
            }
        };
        for y in 0..10 {
            let run_start = runs.len() as u16;
            let mut x = 0i32;
            while x < 28 {
                let Some(a) = band_alpha(x, y) else {
                    x += 1;
                    continue;
                };
                let start = x;
                x += 1;
                while x < 28 && band_alpha(x, y) == Some(a) {
                    x += 1;
                }
                runs.push(PixelRun {
                    x_start: start as i16,
                    x_end: x as i16,
                    color: shadow_rgb.with_alpha(a).to_array(),
                });
            }
            let run_end = runs.len() as u16;
            if run_end > run_start {
                rows.push(RunRow {
                    y: y as i16,
                    start: run_start,
                    end: run_end,
                });
            }
        }
        BakedGrid { rows, runs }
    })
}

enum DepthItem {
    Rock {
        depth: f32,
        x: f32,
        y: f32,
        kind: usize,
        pixel: f32,
        alpha: f32,
    },
    Planet {
        depth: f32,
        idx: usize,
    },
    Roger {
        depth: f32,
    },
    Bot {
        depth: f32,
        x: f32,
        y: f32,
        bot_idx: u8,
        palette_idx: u8,
        pixel: f32,
        pose: OrbitPose,
        state: RobotFaceState,
        calm: bool,
        build_step: Option<u8>,
        is_settled: bool,
        bot_alpha: f32,
        alpha: f32,
        hot: f32,
    },
    Sign {
        depth: f32,
        x: f32,
        y: f32,
        pixel: f32,
        sign: OrbitSign,
        alpha: f32,
        sign_alpha: f32,
        hot: f32,
        phase: f32,
    },
    TrailDot {
        depth: f32,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
    },
}

impl DepthItem {
    fn depth(&self) -> f32 {
        match *self {
            Self::Rock { depth, .. }
            | Self::Planet { depth, .. }
            | Self::Roger { depth }
            | Self::Bot { depth, .. }
            | Self::Sign { depth, .. }
            | Self::TrailDot { depth, .. } => depth,
        }
    }
}

const fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

#[allow(clippy::too_many_arguments)]
pub fn emit_orbit25(
    out: &mut Vec<QuadInstance>,
    cache: &mut Orbit25Cache,
    clip_rect: [f32; 4],
    bounds: Rect,
    scale: f32,
    time_sec: f32,
    active_workers: u32,
    dark_mode: bool,
    accent: Color,
    scene_params: &OrbitSceneParams,
) {
    emit_orbit25_inner(
        out,
        cache,
        clip_rect,
        bounds,
        scale,
        time_sec,
        active_workers,
        dark_mode,
        accent,
        scene_params,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn emit_orbit25_cached(
    out: &mut Vec<QuadInstance>,
    cache: &mut Orbit25Cache,
    clip_rect: [f32; 4],
    bounds: Rect,
    phys_target: (f32, f32),
    scale: f32,
    time_sec: f32,
    active_workers: u32,
    dark_mode: bool,
    accent: Color,
    scene_params: &OrbitSceneParams,
) {
    emit_orbit25_inner(
        out,
        cache,
        clip_rect,
        bounds,
        scale,
        time_sec,
        active_workers,
        dark_mode,
        accent,
        scene_params,
        Some(phys_target),
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_orbit25_inner(
    out: &mut Vec<QuadInstance>,
    cache: &mut Orbit25Cache,
    clip_rect: [f32; 4],
    bounds: Rect,
    scale: f32,
    time_sec: f32,
    _active_workers: u32,
    dark_mode: bool,
    _accent: Color,
    scene_params: &OrbitSceneParams,
    cached_target: Option<(f32, f32)>,
) {
    let phys_bounds = Rect::new(
        bounds.x * scale,
        bounds.y * scale,
        bounds.width * scale,
        bounds.height * scale,
    );
    if phys_bounds.width < 8.0 || phys_bounds.height < 8.0 {
        return;
    }

    let clip = intersect_clip(clip_rect, phys_bounds);
    if clip[2] <= 0.0 || clip[3] <= 0.0 {
        return;
    }

    let eff_time = if scene_params.is_still { 0.0 } else { time_sec };
    let scene = compute_orbit_scene(bounds, eff_time, scene_params);
    let cx = scene.stage.center_x * scale;
    let cy = scene.stage.center_y * scale;
    let stage_radius = scene.stage.radius * scale;
    let unit = scene.stage.unit * scale;

    let is_quiet_light = scene_params.is_quiet_light;
    let is_card_open = scene_params.is_card_open;
    let light_palette = !dark_mode;
    let card_dim = if is_card_open { 0.45 } else { 1.0 };
    let high_res = cached_target.is_some();

    let backdrop_key = BackdropKey {
        clip: [
            clip[0].to_bits(),
            clip[1].to_bits(),
            clip[2].to_bits(),
            clip[3].to_bits(),
        ],
        bounds: [
            bounds.x.to_bits(),
            bounds.y.to_bits(),
            bounds.width.to_bits(),
            bounds.height.to_bits(),
        ],
        side_inset_bits: scene_params.side_inset.to_bits(),
        lifted_chrome: scene_params.lifted_chrome,
        scale_bits: scale.to_bits(),
        dark_mode,
        is_quiet_light,
        is_card_open,
        high_res,
    };

    if cache.backdrop_key != Some(backdrop_key) {
        rebuild_backdrop_cache(
            cache,
            clip,
            phys_bounds,
            cx,
            cy,
            stage_radius,
            scale,
            light_palette,
            is_quiet_light,
            is_card_open,
            high_res,
        );
        cache.backdrop_key = Some(backdrop_key);
        cache.backdrop_version = cache.backdrop_version.wrapping_add(1).max(1);
    }

    let parallax = if scene_params.is_still {
        [0.0, 0.0]
    } else {
        scene_params.parallax
    };

    if let Some((target_w, target_h)) = cached_target {
        let tw = target_w.max(1.0);
        let th = target_h.max(1.0);
        out.push(QuadInstance {
            bounds: [
                phys_bounds.x,
                phys_bounds.y,
                phys_bounds.width,
                phys_bounds.height,
            ],
            clip_rect: clip,
            corner_radii: [0.0; 4],
            bg_color: [1.0, 1.0, 1.0, 1.0],
            border_color: [0.0; 4],
            params: [0.0, 0.0, 5.0, 0.0],
            uv_rect: [
                phys_bounds.x / tw,
                phys_bounds.y / th,
                (phys_bounds.x + phys_bounds.width) / tw,
                (phys_bounds.y + phys_bounds.height) / th,
            ],
        });
        if !is_quiet_light {
            emit_stars(
                out,
                &cache.stars,
                clip,
                phys_bounds,
                cx,
                cy,
                stage_radius,
                scale,
                eff_time,
                scene_params.is_still,
                !light_palette,
                parallax,
                true,
            );
        }
    } else {
        out.extend_from_slice(&cache.backdrop_pre_twinkle);
        if !is_quiet_light {
            emit_stars(
                out,
                &cache.stars,
                clip,
                phys_bounds,
                cx,
                cy,
                stage_radius,
                scale,
                eff_time,
                scene_params.is_still,
                !light_palette,
                parallax,
                false,
            );
            out.extend_from_slice(&cache.floor_quads);
        }
    }

    emit_orbit_tracks(
        out,
        clip,
        cx,
        cy,
        stage_radius,
        scale,
        eff_time,
        scene_params.turn,
        light_palette,
        is_quiet_light,
        is_card_open,
        &scene.planets,
    );
    if !is_card_open {
        emit_ground_shadows(
            out,
            clip,
            cx,
            cy,
            scale,
            unit,
            light_palette,
            card_dim,
            &scene.planets,
        );
    }

    if !is_card_open && (!scene.bots.is_empty() || scene_params.forging || !cache.sim_sparks.is_empty()) {
        cache.step_sparks(eff_time, &scene.stage, &scene.bots, scene_params, light_palette);
    }

    let beat_tick = if scene_params.beat_tick > 0 {
        scene_params.beat_tick
    } else {
        ((eff_time * 1000.0) / ROBOT_TICK_MS as f32).floor().max(0.0) as u32
    };

    let items = &mut cache.items;
    items.clear();
    if !is_card_open {
        items.push(DepthItem::Roger { depth: 0.0 });
        for (idx, p) in scene.planets.iter().enumerate() {
            items.push(DepthItem::Planet { depth: p.depth, idx });
        }
    }

    let active_focus = scene_params
        .focused_planet
        .filter(|&fp| fp < scene.planets.len());

    if !is_quiet_light {
        let rocks: &[RockConst] = if bounds.width >= 320.0 {
            &cache.rocks_large
        } else {
            &cache.rocks_small
        };
        let rock_alpha = if active_focus.is_some() {
            0.4
        } else if is_card_open {
            0.72
        } else {
            0.85
        };
        let rock_drift = eff_time * 0.0005 + scene_params.turn;
        for rc in rocks {
            let angle = rc.base_angle + rock_drift;
            let (sin_a, cos_a) = angle.sin_cos();
            let near = sin_a * rc.ring;
            let x = cx + cos_a * rc.ring * stage_radius;
            let y = cy + near * stage_radius * ORBIT_TILT + rc.y_jitter * scale;
            let pixel = ((1.0 + near * 0.24) * rc.pixel_mul * unit).max(1.0);
            items.push(DepthItem::Rock {
                depth: near,
                x,
                y,
                kind: rc.kind,
                pixel,
                alpha: rock_alpha,
            });
        }
    }

    if !is_card_open {
        for bot in &scene.bots {
            if bot.tucked {
                continue;
            }
            emit_bot_items(
                items,
                bot,
                &scene.stage,
                scale,
                eff_time,
                scene_params.is_still,
                active_focus,
                is_quiet_light,
                card_dim,
            );
        }
    }

    items.sort_by(|a, b| a.depth().total_cmp(&b.depth()));

    let has_focus = active_focus.is_some();
    let flare = cache.roger_flare.max(scene_params.flare);
    for item in items.iter() {
        match *item {
            DepthItem::Rock {
                x,
                y,
                kind,
                pixel,
                alpha,
                ..
            } => {
                emit_rock(out, clip, x, y, kind, pixel, light_palette, alpha);
            }
            DepthItem::Planet { idx, .. } => {
                let p = &scene.planets[idx];
                let spec_idx = p.spec_idx % PLANET_STYLE_COUNT;
                let spec = &PLANET_SPECS[spec_idx];
                let p_cache = &mut cache.planets[spec_idx];
                let px = p.pixel * scale;
                let p_x = p.x * scale;
                let p_y = p.y * scale;
                let alpha = (1.0 - p.dim * DIMMED) * card_dim;
                if let Some(ring_back) = &p_cache.ring_back {
                    emit_baked_grid(out, clip, p_x, p_y, px, ring_back, alpha);
                }
                emit_planet_body(out, clip, p, p_x, p_y, px, alpha, spec, p_cache);
                if let Some(ring_front) = &p_cache.ring_front {
                    emit_baked_grid(out, clip, p_x, p_y, px, ring_front, alpha);
                }
            }
            DepthItem::Roger { .. } => {
                let (roger_state, roger_tick) = if !scene_params.is_still
                    && scene_params.nod > 0
                    && scene_params.nod < 1000
                {
                    let step = ((f32::from(scene_params.nod) / 1000.0) * ROGER_NOD_TICKS as f32)
                        .floor() as u32;
                    (RobotFaceState::RogerThat, step.min(ROGER_NOD_TICKS - 1))
                } else {
                    (RobotFaceState::Idle, beat_tick)
                };
                let roger_px = ROGER_PIXEL * unit * (1.0 + flare * 0.06);
                let size = (16.0 * roger_px).round().max(16.0);
                let ox = (cx - size * 0.5).round();
                let oy = (cy - size * 0.5).round();
                emit_orbit_roger(
                    out,
                    clip,
                    ox,
                    oy,
                    size,
                    roger_state,
                    roger_tick,
                    scene_params.is_still,
                    card_dim,
                );
                if scene_params.has_reply {
                    emit_reply_sign(out, clip, cx + 36.0 * unit, cy - 40.0 * unit, 2.5 * unit);
                }
            }
            DepthItem::Bot {
                x,
                y,
                bot_idx,
                palette_idx,
                pixel,
                pose,
                state,
                calm,
                build_step,
                is_settled,
                bot_alpha,
                alpha,
                hot,
                ..
            } => {
                if is_settled && matches!(pose, OrbitPose::Stand) {
                    emit_pixel_shadow(out, clip, x, y + 7.0 * pixel, pixel * 0.42, 0.5 * alpha);
                }
                let draw_pixel = pixel * (1.0 + hot * 0.14);
                let size = (16.0 * draw_pixel).round().max(8.0);
                let ox = (x - size * 0.5).round();
                let oy = (y - size * 0.5).round();
                emit_orbit_crew_bot(
                    out,
                    clip,
                    ox,
                    oy,
                    size,
                    bot_idx,
                    palette_idx,
                    state,
                    beat_tick,
                    calm,
                    scene_params.is_still,
                    build_step,
                    bot_alpha,
                );
            }
            DepthItem::Sign {
                x,
                y,
                pixel,
                sign,
                alpha,
                sign_alpha,
                hot,
                phase,
                ..
            } => {
                emit_sign(
                    out,
                    clip,
                    x,
                    y,
                    pixel,
                    scale,
                    sign,
                    eff_time,
                    phase,
                    hot,
                    alpha,
                    sign_alpha,
                    !has_focus && !is_quiet_light && !is_card_open && !scene_params.is_still,
                );
            }
            DepthItem::TrailDot {
                x, y, size, color, ..
            } => {
                let sz = size.round().max(1.0);
                push_solid(
                    out,
                    clip,
                    [(x - sz * 0.5).round(), (y - sz * 0.5).round(), sz, sz],
                    color,
                );
            }
        }
    }

    if !is_card_open {
        if !cache.sim_sparks.is_empty() {
            for spark in &cache.sim_sparks {
                let fade = (((1.0 - spark.age / spark.life) * 4.0).ceil() / 4.0).clamp(0.0, 1.0);
                let sz = (spark.size * 2.2 * unit * fade).max(1.5 * scale).round();
                let sx = (spark.x * scale - sz * 0.5).round();
                let sy = (spark.y * scale - sz * 0.5).round();
                push_solid(
                    out,
                    clip,
                    [sx, sy, sz, sz],
                    spark.color.with_alpha(fade * card_dim),
                );
            }
        } else {
            for spark in &scene.sparks {
                let [r, g, b] = spark.rgb;
                let fade = ((spark.alpha * 4.0).ceil() / 4.0).clamp(0.0, 1.0);
                let sz = (spark.size * scale).round().max(1.0);
                push_solid(
                    out,
                    clip,
                    [
                        (spark.x * scale - sz * 0.5).round(),
                        (spark.y * scale - sz * 0.5).round(),
                        sz,
                        sz,
                    ],
                    rgb8(r, g, b).with_alpha(fade * card_dim),
                );
            }
        }
    }
}

fn orbit_bot_face_state(
    pose: OrbitPose,
    sign: Option<OrbitSign>,
    color_mood: OrbitMood,
    is_forging: bool,
    going_home: bool,
) -> RobotFaceState {
    if is_forging {
        return RobotFaceState::Starting;
    }
    if going_home {
        return RobotFaceState::Done;
    }
    match color_mood {
        OrbitMood::Failed => RobotFaceState::Failed,
        OrbitMood::Asleep => RobotFaceState::Asleep,
        OrbitMood::Awake => match pose {
            OrbitPose::Orbit => RobotFaceState::Working,
            OrbitPose::Park => RobotFaceState::NeedsYou,
            OrbitPose::Stand if sign == Some(OrbitSign::Review) => RobotFaceState::Review,
            OrbitPose::Stand => RobotFaceState::Idle,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_bot_items(
    items: &mut Vec<DepthItem>,
    bot: &OrbitBotGeom,
    stage: &roger_core::OrbitStageGeom,
    scale: f32,
    time_sec: f32,
    is_still: bool,
    focused_planet: Option<usize>,
    is_quiet_light: bool,
    card_dim: f32,
) {
    let dimmed_by_focus =
        !bot.host_is_roger && focused_planet.is_some_and(|fp| bot.planet_idx != fp);
    let is_settled = !bot.is_forging && !bot.is_flying && !bot.going_home;
    let is_lit = !dimmed_by_focus && (bot.hovered || bot.selected);
    let hot = if dimmed_by_focus { 0.0 } else { bot.hot };
    let is_waiting = bot.pose == OrbitPose::Park;
    let base_alpha = if is_settled && !is_lit {
        1.0 - bot.host_dim * DIMMED
    } else {
        1.0
    };
    let alpha = base_alpha * card_dim;
    let bot_alpha = if is_waiting && !is_lit {
        alpha * (0.84 + 0.16 * hot)
    } else {
        alpha
    };
    let sign_alpha = if is_lit {
        card_dim
    } else {
        alpha * (0.76 + 0.24 * hot)
    };
    let calm = is_waiting && !is_lit;
    let color_mood = if is_lit && bot.mood == OrbitMood::Asleep {
        OrbitMood::Awake
    } else {
        bot.mood
    };
    let state = orbit_bot_face_state(bot.pose, bot.sign, color_mood, bot.is_forging, bot.going_home);

    let b_pixel = bot.pixel * scale;
    let bx = bot.x * scale;
    let by = bot.y * scale;

    if is_settled && bot.pose == OrbitPose::Orbit {
        let pal = crew_face_palette(bot.palette_idx);
        if hot > 0.2 {
            for i in 0..48 {
                let a = (i as f32 / 48.0) * TAU;
                let (px, py, _, pd) = lap_point_for(
                    bot.host_x,
                    bot.host_y,
                    bot.host_scale,
                    bot.host_depth,
                    bot.host_radius,
                    bot.host_gap,
                    stage.unit,
                    bot.slot,
                    a,
                );
                items.push(DepthItem::TrailDot {
                    depth: pd - 0.001,
                    x: px * scale,
                    y: py * scale,
                    size: 2.0 * scale,
                    color: pal.b.with_alpha(0.55 * card_dim),
                });
            }
        }
        if !is_quiet_light {
            for t in 1..9 {
                let ta = bot.lap_angle - 0.20 - (t as f32) * 0.13;
                let (px, py, _, pd) = lap_point_for(
                    bot.host_x,
                    bot.host_y,
                    bot.host_scale,
                    bot.host_depth,
                    bot.host_radius,
                    bot.host_gap,
                    stage.unit,
                    bot.slot,
                    ta,
                );
                let dot_sz = (b_pixel * (1.5 - t as f32 * 0.12))
                    .round()
                    .max(1.5 * scale);
                let col = if t < 4 { pal.b } else { pal.m }
                    .with_alpha(alpha * (1.0 - t as f32 * 0.09).max(0.15));
                items.push(DepthItem::TrailDot {
                    depth: pd - 0.001,
                    x: px * scale,
                    y: py * scale,
                    size: dot_sz,
                    color: col,
                });
            }
        }
    }

    let is_hopping = !is_still
        && !bot.is_forging
        && !bot.going_home
        && bot.pose == OrbitPose::Stand
        && bot.mood == OrbitMood::Awake;
    let hop = if is_hopping {
        ((time_sec * 0.14 + bot.phase).sin() * 0.6).round() * b_pixel * 0.5
    } else {
        0.0
    };

    items.push(DepthItem::Bot {
        depth: bot.depth,
        x: bx,
        y: by + hop,
        bot_idx: bot.bot_idx,
        palette_idx: bot.palette_idx,
        pixel: b_pixel,
        pose: bot.pose,
        state,
        calm,
        build_step: bot.build_step,
        is_settled,
        bot_alpha,
        alpha,
        hot,
    });

    if let Some(sign) = bot.sign.filter(|_| is_settled) {
        items.push(DepthItem::Sign {
            depth: bot.depth + 0.01,
            x: bx,
            y: by,
            pixel: b_pixel,
            sign,
            alpha,
            sign_alpha,
            hot,
            phase: bot.phase,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn rebuild_backdrop_cache(
    cache: &mut Orbit25Cache,
    clip: [f32; 4],
    phys_bounds: Rect,
    cx: f32,
    cy: f32,
    stage_radius: f32,
    scale: f32,
    light: bool,
    is_quiet_light: bool,
    is_card_open: bool,
    high_res: bool,
) {
    cache.backdrop_pre_twinkle.clear();
    cache.floor_quads.clear();

    let sky = if light {
        rgb8(0xe9, 0xeb, 0xf1)
    } else {
        rgb8(0x0d, 0x0e, 0x11)
    };
    push_solid(
        &mut cache.backdrop_pre_twinkle,
        clip,
        [
            phys_bounds.x,
            phys_bounds.y,
            phys_bounds.width,
            phys_bounds.height,
        ],
        sky,
    );

    if is_quiet_light {
        return;
    }

    emit_nebula_haze(
        &mut cache.backdrop_pre_twinkle,
        clip,
        phys_bounds,
        light,
        high_res,
    );
    emit_floor_disc(
        &mut cache.floor_quads,
        clip,
        cx,
        cy,
        stage_radius,
        scale,
        light,
        is_card_open,
        high_res,
    );
}

fn nebula_runs_low() -> &'static [(u16, u16, u16, u8)] {
    static RUNS: OnceLock<Vec<(u16, u16, u16, u8)>> = OnceLock::new();
    RUNS.get_or_init(|| build_nebula_runs(136, 86))
}

fn nebula_runs_high() -> &'static [(u16, u16, u16, u8)] {
    static RUNS: OnceLock<Vec<(u16, u16, u16, u8)>> = OnceLock::new();
    RUNS.get_or_init(|| build_nebula_runs(300, 190))
}

fn build_nebula_runs(cols: i32, rows: i32) -> Vec<(u16, u16, u16, u8)> {
    let mut out = Vec::with_capacity((cols * rows / 5) as usize);
    for row in 0..rows {
        let mut col = 0i32;
        while col < cols {
            let lvl = haze_level(col, row, cols, rows);
            if lvl == 0 {
                col += 1;
                continue;
            }
            let start = col;
            col += 1;
            while col < cols && haze_level(col, row, cols, rows) == lvl {
                col += 1;
            }
            out.push((row as u16, start as u16, col as u16, lvl));
        }
    }
    out
}

fn emit_nebula_haze(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    bounds: Rect,
    light: bool,
    high_res: bool,
) {
    let (cols, rows, runs) = if high_res {
        (300.0_f32, 190.0_f32, nebula_runs_high())
    } else {
        (136.0_f32, 86.0_f32, nebula_runs_low())
    };
    let cell_w = bounds.width / cols;
    let cell_h = bounds.height / rows;
    let fills = if light {
        [rgb8(0xe3, 0xe6, 0xf0), rgb8(0xdc, 0xe0, 0xee)]
    } else {
        [rgb8(0x10, 0x12, 0x1a), rgb8(0x14, 0x17, 0x24)]
    };

    for &(row, start, end, lvl) in runs {
        let y0 = (bounds.y + f32::from(row) * cell_h).round();
        let y1 = (bounds.y + f32::from(row + 1) * cell_h).round();
        let h = y1 - y0;
        if h <= 0.0 {
            continue;
        }
        let x0 = (bounds.x + f32::from(start) * cell_w).round();
        let x1 = (bounds.x + f32::from(end) * cell_w).round();
        let w = x1 - x0;
        if w > 0.0 {
            push_solid(out, clip, [x0, y0, w, h], fills[(lvl - 1).min(1) as usize]);
        }
    }
}

fn haze_level(col: i32, row: i32, cols: i32, rows: i32) -> u8 {
    let hx = col as f32 * (300.0 / cols as f32);
    let hy = row as f32 * (190.0 / rows as f32);
    let n = smooth_noise(hx * 0.018, hy * 0.026, 3.0) * 0.65
        + smooth_noise(hx * 0.05, hy * 0.06, 9.0) * 0.35;
    let lvl = ((n - 0.5) * 9.0 + dither(col, row)).floor();
    if lvl <= 0.0 {
        0
    } else {
        lvl.min(2.0) as u8
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_stars(
    out: &mut Vec<QuadInstance>,
    stars: &[StarConst; 150],
    clip: [f32; 4],
    bounds: Rect,
    cx: f32,
    cy: f32,
    stage_radius: f32,
    scale: f32,
    time_sec: f32,
    is_still: bool,
    dark_mode: bool,
    parallax: [f32; 2],
    skip_floor: bool,
) {
    let layer_colors = [
        rgb8(0x4b, 0x50, 0x63),
        rgb8(0x7c, 0x82, 0x96),
        rgb8(0xc6, 0xcb, 0xdb),
    ];
    let light_star = rgb8(0xa9, 0xb0, 0xc4);
    let gold_star = rgb8(0xea, 0xd2, 0x92);
    let shifts = [7.0_f32, 12.0, 20.0];
    let pad = 20.0 * scale;
    let span_w = bounds.width + pad * 2.0;
    let span_h = bounds.height + pad * 2.0;
    let floor_rx = (stage_radius * FLOOR_REACH).max(1.0);
    let floor_ry = (floor_rx * ORBIT_TILT).max(1.0);

    for star in stars {
        let is_twinkling = star.tone > 0.96 && !is_still;
        if is_twinkling && (time_sec * 0.25 + star.tone * 99.0).sin() > 0.5 {
            continue;
        }
        let shift = shifts[star.layer] * scale;
        let size = (if star.layer == 2 { 3.0 } else { 2.0 } * scale)
            .round()
            .max(1.0);
        let sx = (bounds.x + star.fx * span_w - pad - parallax[0] * shift - size * 0.5).round();
        let sy = (bounds.y + star.fy * span_h - pad - parallax[1] * shift * 0.7 - size * 0.5)
            .round();
        if skip_floor {
            let fx = (sx + size * 0.5 - cx) / floor_rx;
            let fy = (sy + size * 0.5 - cy) / floor_ry;
            if fx * fx + fy * fy < 0.92 {
                continue;
            }
        }
        let col = if !dark_mode {
            light_star
        } else if star.tone < 0.14 {
            gold_star
        } else {
            layer_colors[star.layer]
        };
        push_solid(out, clip, [sx, sy, size, size], col);
        if star.layer == 2 && star.tone > 0.70 {
            let halo = col.with_alpha(0.35);
            push_solid(out, clip, [sx - size, sy, size, size], halo);
            push_solid(out, clip, [sx + size, sy, size, size], halo);
            push_solid(out, clip, [sx, sy - size, size, size], halo);
            push_solid(out, clip, [sx, sy + size, size, size], halo);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_floor_disc(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    cx: f32,
    cy: f32,
    stage_radius: f32,
    scale: f32,
    light: bool,
    is_card_open: bool,
    high_res: bool,
) {
    let floor_rx = stage_radius * FLOOR_REACH;
    let half_cols = if high_res {
        170i32
    } else {
        ((floor_rx / (3.4 * scale)).round() as i32).clamp(36, 78)
    };
    let half_rows = ((half_cols as f32 * ORBIT_TILT).ceil() as i32).max(24);
    let cell_w = floor_rx / half_cols as f32;
    let cell_h = (floor_rx * ORBIT_TILT) / half_rows as f32;

    let sky = if light {
        rgb8(0xe9, 0xeb, 0xf1)
    } else {
        rgb8(0x0d, 0x0e, 0x11)
    };
    let bands = if light {
        [
            rgb8(0xdd, 0xe1, 0xeb),
            rgb8(0xd5, 0xda, 0xe7),
            rgb8(0xcc, 0xd2, 0xe2),
            rgb8(0xc2, 0xc9, 0xdd),
        ]
    } else {
        [
            rgb8(0x13, 0x16, 0x20),
            rgb8(0x19, 0x1d, 0x2a),
            rgb8(0x20, 0x25, 0x36),
            rgb8(0x28, 0x30, 0x47),
        ]
    };
    let warmth_mul = if is_card_open { 0.45 } else { 1.0 };

    let origin_x = cx - half_cols as f32 * cell_w;
    let origin_y = cy - half_rows as f32 * cell_h;

    for row in 0..(half_rows * 2) {
        let dy = (row as f32 - half_rows as f32 + 0.5) / ORBIT_TILT;
        let y0 = (origin_y + row as f32 * cell_h).round();
        let y1 = (origin_y + (row + 1) as f32 * cell_h).round();
        let h = y1 - y0;
        if h <= 0.0 {
            continue;
        }

        let mut col = 0i32;
        let total_cols = half_cols * 2;
        while col < total_cols {
            let Some(key) = floor_cell_key(col, row, half_cols, dy) else {
                col += 1;
                continue;
            };
            let start = col;
            col += 1;
            while col < total_cols && floor_cell_key(col, row, half_cols, dy) == Some(key) {
                col += 1;
            }
            let x0 = (origin_x + start as f32 * cell_w).round();
            let x1 = (origin_x + col as f32 * cell_w).round();
            let w = x1 - x0;
            if w <= 0.0 {
                continue;
            }
            let band_idx = (key & 0x03) as usize;
            let warmth_step = (key >> 2) as f32;
            let base = if is_card_open {
                mix_color(sky, bands[band_idx], 0.72)
            } else {
                bands[band_idx]
            };
            let color = if warmth_step > 0.0 {
                let factor = (warmth_step / 4.0) * (if light { 0.55 } else { 0.42 }) * warmth_mul;
                mix_color(base, ROGER_GOLD, factor)
            } else {
                base
            };
            push_solid(out, clip, [x0, y0, w, h], color);
        }
    }
}

fn floor_cell_key(col: i32, row: i32, half_cols: i32, dy: f32) -> Option<u8> {
    let dx = col as f32 - half_cols as f32 + 0.5;
    let q = (dx.hypot(dy) / half_cols as f32) * FLOOR_REACH;
    if q >= FLOOR_REACH {
        return None;
    }
    let grain = dither(col, row);
    if q > 1.13 && grain > (FLOOR_REACH - q) / 0.07 {
        return None;
    }
    let band = (((FLOOR_REACH - q) / FLOOR_REACH) * 4.0 + (grain - 0.5) * 0.55)
        .clamp(0.0, 3.99)
        .floor() as u8;
    let warmth_raw = (((0.44 - q) / 0.44) * 4.0 + grain).floor();
    let warmth = warmth_raw.clamp(0.0, 4.0) as u8;
    Some(band | (warmth << 2))
}

#[allow(clippy::too_many_arguments)]
fn emit_orbit_tracks(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    cx: f32,
    cy: f32,
    stage_radius: f32,
    scale: f32,
    time_sec: f32,
    turn: f32,
    light: bool,
    is_quiet_light: bool,
    is_card_open: bool,
    planets: &[OrbitPlanetGeom],
) {
    let base_color = if light {
        rgb8(0x9a, 0xa2, 0xb8)
    } else {
        rgb8(0x3f, 0x45, 0x58)
    };
    let gap = if is_quiet_light { 7.0 } else { 9.0 } * scale;
    let dot_size = (if is_quiet_light { 1.5 } else { 2.0 } * scale)
        .round()
        .max(1.0);
    let half_dot = dot_size * 0.5;
    let cx_off = cx - half_dot;
    let cy_off = cy - half_dot;
    let (init_sin, init_cos) = (time_sec * 0.0008 + turn).sin_cos();
    let card_track_dim = if is_card_open { 0.50 } else { 1.0 };

    for p in planets {
        let spec_idx = p.spec_idx % PLANET_STYLE_COUNT;
        let hot_mix = (p.hot * 8.0).round() / 10.0;
        let track_color = if hot_mix > 0.0 {
            mix_color(base_color, PLANET_SPECS[spec_idx].palette[0], hot_mix)
        } else {
            base_color
        };
        let reach = p.ring * stage_radius;
        let reach_y = reach * ORBIT_TILT;
        let count = ((reach * TAU) / gap).round().clamp(36.0, 260.0) as usize;
        let (step_sin, step_cos) = (TAU / count as f32).sin_cos();
        let size_fade = (p.size * 2.0).min(1.0);
        let mut s = init_sin;
        let mut c = init_cos;
        for _ in 0..count {
            let x = (cx_off + c * reach).round();
            let y = (cy_off + s * reach_y).round();
            let strength = if is_quiet_light {
                (0.30 + p.hot * 0.60).clamp(0.15, 0.95)
            } else {
                (0.55 + s * 0.30 + p.hot * 0.15).clamp(0.20, 0.95)
            };
            let alpha = strength * size_fade * card_track_dim;
            push_solid_arr(
                out,
                clip,
                [x, y, dot_size, dot_size],
                [track_color.r, track_color.g, track_color.b, alpha],
            );
            let next_c = c * step_cos - s * step_sin;
            let next_s = s * step_cos + c * step_sin;
            c = next_c;
            s = next_s;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ground_shadows(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    cx: f32,
    cy: f32,
    scale: f32,
    unit: f32,
    light: bool,
    card_dim: f32,
    planets: &[OrbitPlanetGeom],
) {
    let roger_alpha_mul = (if light { 0.40 } else { 1.0 }) * card_dim;
    let planet_alpha_mul = (if light { 0.34 } else { 1.0 }) * card_dim;
    emit_pixel_shadow(
        out,
        clip,
        cx + 2.0 * unit,
        cy + 31.0 * unit,
        3.6 * unit,
        roger_alpha_mul,
    );
    for p in planets {
        let px = p.x * scale;
        let py = p.y * scale;
        let r_px = p.radius_px * scale;
        let sx = px + (px - cx) * 0.05 * (1.0 - p.focus_t);
        let sy = py + r_px * 1.12;
        emit_pixel_shadow(
            out,
            clip,
            sx,
            sy,
            (r_px * 2.3) / 28.0,
            planet_alpha_mul * (1.0 - p.dim * 0.5),
        );
    }
}

fn emit_pixel_shadow(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    cx: f32,
    cy: f32,
    px: f32,
    alpha_mul: f32,
) {
    if px <= 0.0 || alpha_mul <= 0.001 {
        return;
    }
    let ox = (cx - 14.0 * px).round();
    let oy = (cy - 5.0 * px).round();
    emit_baked_grid(out, clip, ox, oy, px, shadow_grid(), alpha_mul);
}

fn emit_baked_grid(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    ox: f32,
    oy: f32,
    px: f32,
    grid: &BakedGrid,
    alpha: f32,
) {
    for row in &grid.rows {
        let py0 = (oy + f32::from(row.y) * px).round();
        let py1 = (oy + f32::from(row.y + 1) * px).round();
        let h = py1 - py0;
        if h <= 0.0 {
            continue;
        }
        for run in &grid.runs[usize::from(row.start)..usize::from(row.end)] {
            let px0 = (ox + f32::from(run.x_start) * px).round();
            let px1 = (ox + f32::from(run.x_end) * px).round();
            let w = px1 - px0;
            if w > 0.0 {
                let mut col = run.color;
                col[3] *= alpha;
                push_solid_arr(out, clip, [px0, py0, w, h], col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_planet_body(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    p: &OrbitPlanetGeom,
    p_x: f32,
    p_y: f32,
    px: f32,
    alpha: f32,
    spec: &PlanetSpec,
    p_cache: &mut PlanetCache,
) {
    let r = spec.radius;
    let rf = r as f32;
    let slide = p.spin.floor() as i32;
    let cloud_slide = (p.spin * 1.7).floor() as i32;
    let light_bucket =
        ((p.light_y.atan2(p.light_x) * (LIGHT_BUCKETS / TAU)).round() as i16).rem_euclid(720);
    let lamps = (p.activity * 6.0).round().clamp(0.0, 6.0) as u8;
    let ox = (p_x - rf * px).round();
    let oy = (p_y - rf * px).round();

    p_cache.ensure_baked(spec, slide, cloud_slide, light_bucket, lamps);
    emit_baked_grid(out, clip, ox, oy, px, &p_cache.baked_body, alpha);

    for &(gear, angle) in spec.gear {
        let rows = gear_rows(gear);
        let is_land_hut = matches!(spec.surface, Surface::Land) && matches!(gear, GearKind::Hut);
        let b_col = if is_land_hut {
            rgb8(0xa7, 0xad, 0xb6)
        } else {
            spec.palette[0]
        };
        let m_col = if is_land_hut {
            rgb8(0x6b, 0x71, 0x7c)
        } else {
            spec.palette[1]
        };
        let h_col = if matches!(gear, GearKind::Hut) {
            LAMP
        } else {
            spec.palette[2]
        };
        let gx_off = (angle.sin() * rf).round() as i32 - (rows[0].len() as i32 / 2);
        let gy_off = -(angle.cos() * rf).round() as i32 - rows.len() as i32 + 2;
        emit_char_rows(
            out,
            clip,
            ox + (r + gx_off) as f32 * px,
            oy + (r + gy_off) as f32 * px,
            px,
            rows,
            |ch| match ch {
                b'B' => Some(b_col.with_alpha(alpha)),
                b'M' => Some(m_col.with_alpha(alpha)),
                b'H' => Some(h_col.with_alpha(alpha)),
                b'V' => Some(ROGER_VISOR.with_alpha(alpha)),
                _ => None,
            },
        );
    }
}

fn ring_pixel_color(
    spec: &PlanetSpec,
    x: i32,
    y: i32,
    rf: f32,
    reach: f32,
    front: bool,
) -> Option<Color> {
    let xf = x as f32;
    let yf = y as f32;
    let across = yf + xf * 0.20;
    if (across >= 0.0) != front {
        return None;
    }
    let dist = xf.hypot(across / 0.24);
    if dist < rf + 3.5 || dist > reach - 1.0 {
        return None;
    }
    if (dist - rf - 7.6).abs() < 0.9 || noise_at(xf, yf, 2.0) < 0.07 {
        return None;
    }
    let ink = if dist > rf + 8.0 {
        1
    } else if dist > rf + 5.4 {
        4
    } else {
        2
    };
    Some(mix_color(
        spec.palette[ink],
        NIGHT,
        if front { 0.04 } else { 0.34 },
    ))
}

#[allow(clippy::too_many_arguments)]
fn emit_rock(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    x: f32,
    y: f32,
    kind: usize,
    pixel: f32,
    light: bool,
    alpha: f32,
) {
    let rows = ROCK_ROWS[kind % ROCK_ROWS.len()];
    let (b, m, h) = if light {
        (
            rgb8(0xa4, 0xab, 0xbd),
            rgb8(0x86, 0x8d, 0xa1),
            rgb8(0xc3, 0xc9, 0xd8),
        )
    } else {
        (
            rgb8(0x4a, 0x4d, 0x5b),
            rgb8(0x30, 0x32, 0x3d),
            rgb8(0x6a, 0x6e, 0x80),
        )
    };
    let w = rows[0].len() as f32 * pixel;
    let ht = rows.len() as f32 * pixel;
    emit_char_rows(
        out,
        clip,
        (x - w * 0.5).round(),
        (y - ht * 0.5).round(),
        pixel,
        rows,
        |ch| match ch {
            b'B' => Some(b.with_alpha(alpha)),
            b'M' => Some(m.with_alpha(alpha)),
            b'H' => Some(h.with_alpha(alpha)),
            _ => None,
        },
    );
}

fn emit_reply_sign(out: &mut Vec<QuadInstance>, clip: [f32; 4], x: f32, y: f32, pixel: f32) {
    let pixel = pixel.max(1.0);
    let ox = (x - SIGN_REPLY[0].len() as f32 * pixel * 0.5).round();
    let oy = (y - SIGN_REPLY.len() as f32 * pixel * 0.5).round();
    emit_char_rows(out, clip, ox, oy, pixel, &SIGN_REPLY, |ch| match ch {
        b'B' => Some(rgb8(0xea, 0xd2, 0x92)),
        b'V' => Some(ROGER_VISOR),
        _ => None,
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_sign(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    bot_x: f32,
    bot_y: f32,
    bot_pixel: f32,
    scale: f32,
    sign: OrbitSign,
    time_sec: f32,
    phase: f32,
    hot: f32,
    alpha: f32,
    sign_alpha: f32,
    show_pulse: bool,
) {
    let sp = (bot_pixel * 0.82).max(1.0);
    let (rows, b_col, h_col, m_col): (&[&str], Color, Color, Color) = match sign {
        OrbitSign::Decision => (
            &SIGN_DECISION,
            rgb8(0xe6, 0xb9, 0x3a),
            Color::WHITE,
            Color::WHITE,
        ),
        OrbitSign::Plan => (
            &SIGN_PLAN,
            rgb8(0x3f, 0xb9, 0x50),
            rgb8(0xe9, 0xfb, 0xec),
            Color::WHITE,
        ),
        OrbitSign::Permission => (
            &SIGN_PERMISSION,
            rgb8(0xe5, 0x68, 0x6c),
            Color::WHITE,
            Color::WHITE,
        ),
        OrbitSign::Review => (
            &SIGN_REVIEW,
            rgb8(0x7f, 0x8a, 0xf2),
            Color::WHITE,
            rgb8(0xce, 0xd2, 0xdc),
        ),
    };

    if show_pulse {
        let wave = (time_sec * 0.02 + phase).rem_euclid(1.0);
        let radius = (9.0 + (wave * 4.0).floor() * 1.5) * bot_pixel;
        let pulse_alpha = (1.0 - wave) * (0.24 + 0.21 * hot) * alpha;
        emit_pixel_circle(
            out,
            clip,
            bot_x,
            bot_y,
            radius,
            scale,
            b_col.with_alpha(pulse_alpha),
        );
    }

    let cols = rows[0].len() as f32;
    let r_count = rows.len() as f32;
    let (cx, cy) = match sign {
        OrbitSign::Review => {
            let flutter = ((time_sec * 0.12).sin() * 0.7).round() * bot_pixel * 0.35;
            (bot_x + 11.0 * bot_pixel, bot_y - 6.0 * bot_pixel + flutter)
        }
        _ => (
            bot_x,
            bot_y - (8.5 + r_count * 0.46) * bot_pixel - hot * 2.0 * scale,
        ),
    };
    let ox = (cx - cols * sp * 0.5).round();
    let oy = (cy - r_count * sp * 0.5).round();

    emit_char_rows(out, clip, ox, oy, sp, rows, |ch| match ch {
        b'B' => Some(b_col.with_alpha(sign_alpha)),
        b'H' => Some(h_col.with_alpha(sign_alpha)),
        b'M' => Some(m_col.with_alpha(sign_alpha)),
        b'V' => Some(ROGER_VISOR.with_alpha(sign_alpha)),
        _ => None,
    });
}

fn emit_pixel_circle(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    cx: f32,
    cy: f32,
    radius: f32,
    scale: f32,
    color: Color,
) {
    let dot = (1.0 * scale).round().max(1.0);
    let steps = ((radius * 4.8) / dot).ceil().clamp(24.0, 96.0) as usize;
    let col = color.to_array();
    let mut prev = (i32::MIN, i32::MIN);
    for i in 0..steps {
        let a = (i as f32 / steps as f32) * TAU;
        let (s, c) = a.sin_cos();
        let u = ((c * radius) / dot).round() as i32;
        let v = ((s * radius) / dot).round() as i32;
        if (u, v) != prev {
            push_solid_arr(
                out,
                clip,
                [
                    (cx + u as f32 * dot - dot * 0.5).round(),
                    (cy + v as f32 * dot - dot * 0.5).round(),
                    dot,
                    dot,
                ],
                col,
            );
            prev = (u, v);
        }
    }
}

fn emit_char_rows<F>(
    out: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    px: f32,
    rows: &[&str],
    color_fn: F,
) where
    F: Fn(u8) -> Option<Color>,
{
    for (row_idx, row) in rows.iter().enumerate() {
        let y0 = (origin_y + row_idx as f32 * px).round();
        let y1 = (origin_y + (row_idx + 1) as f32 * px).round();
        let h = y1 - y0;
        if h <= 0.0 {
            continue;
        }
        let bytes = row.as_bytes();
        let mut x = 0usize;
        while x < bytes.len() {
            let Some(col) = color_fn(bytes[x]) else {
                x += 1;
                continue;
            };
            let start = x;
            x += 1;
            while x < bytes.len() && color_fn(bytes[x]) == Some(col) {
                x += 1;
            }
            let x0 = (origin_x + start as f32 * px).round();
            let x1 = (origin_x + x as f32 * px).round();
            let w = x1 - x0;
            if w > 0.0 {
                push_solid(out, clip, [x0, y0, w, h], col);
            }
        }
    }
}

fn gear_rows(gear: GearKind) -> &'static [&'static str] {
    match gear {
        GearKind::Mast => &[".HH.", ".HH.", "..B.", "..B.", "..B."],
        GearKind::Hut => &["...H..", "..BBB.", ".BBBBB", ".BVHVB", ".BBBBB"],
        GearKind::Tree => &["..H..", ".HBB.", ".BBBM", ".BBMM", "...M."],
        GearKind::Twin => &["HH.....HH", "HH.....HH", ".B.....B.", "..B...B.."],
        GearKind::Dome => &["...HH...", "..HHBB..", ".BBBBBB.", "MBVBBVBM"],
    }
}

fn surface_ink(surface: Surface, x: i32, y: i32, radius: f32) -> usize {
    let xf = x as f32;
    let yf = y as f32;
    match surface {
        Surface::Land => {
            if yf.abs() > radius * 0.86 {
                return 6;
            }
            let n = smooth_noise(xf * 0.17, yf * 0.21, 4.0) * 0.7
                + smooth_noise(xf * 0.40, yf * 0.40, 8.0) * 0.3;
            if n > 0.66 {
                2
            } else if n > 0.57 {
                0
            } else if n > 0.52 {
                1
            } else if n > 0.45 {
                4
            } else {
                5
            }
        }
        Surface::Forge => {
            let n = smooth_noise(xf * 0.23, yf * 0.23, 3.0);
            if (n - 0.5).abs() < 0.045 {
                2
            } else if n > 0.74 {
                3
            } else if n > 0.5 {
                0
            } else {
                1
            }
        }
        Surface::Giant => {
            let wx = (x.rem_euclid(46) - 23) as f32 * 0.7;
            if wx.hypot(yf - radius * 0.3) < 3.0 {
                return 2;
            }
            let band = ((yf + radius + smooth_noise(xf * 0.12, yf * 0.20, 1.0) * 3.2) / 2.1)
                .floor() as i32;
            GIANT_BANDS[band.rem_euclid(GIANT_BANDS.len() as i32) as usize]
        }
        Surface::Ice => {
            let n = smooth_noise(xf * 0.21, yf * 0.21, 6.0);
            if (n - 0.45).abs() < 0.035 {
                1
            } else if n > 0.55 {
                2
            } else if n > 0.40 {
                0
            } else {
                4
            }
        }
        Surface::Candy => {
            let idx = ((yf + xf * 0.45) / 2.0).floor() as i32;
            CANDY_BANDS[idx.rem_euclid(CANDY_BANDS.len() as i32) as usize]
        }
    }
}

fn dither(x: i32, y: i32) -> f32 {
    let idx = ((x & 3) + ((y & 3) << 2)) as usize;
    (f32::from(BAYER[idx]) + 0.5) / 16.0
}

fn noise_at(x: f32, y: f32, seed: f32) -> f32 {
    let s = (x * 127.1 + y * 311.7 + seed * 74.7).sin() * 43758.547;
    s - s.floor()
}

fn smooth_noise(x: f32, y: f32, seed: f32) -> f32 {
    let i = x.floor();
    let j = y.floor();
    let fx = x - i;
    let fy = y - j;
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fy * fy * (3.0 - 2.0 * fy);
    let n00 = noise_at(i, j, seed);
    let n10 = noise_at(i + 1.0, j, seed);
    let n01 = noise_at(i, j + 1.0, seed);
    let n11 = noise_at(i + 1.0, j + 1.0, seed);
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    a + (b - a) * v
}

fn mix_color(a: Color, b: Color, k: f32) -> Color {
    let t = k.clamp(0.0, 1.0);
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}

fn intersect_clip(a: [f32; 4], b: Rect) -> [f32; 4] {
    let x0 = a[0].max(b.x);
    let y0 = a[1].max(b.y);
    let x1 = (a[0] + a[2]).min(b.right());
    let y1 = (a[1] + a[3]).min(b.bottom());
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

#[inline]
fn solid_quad(clip_rect: [f32; 4], bounds: [f32; 4], color: [f32; 4]) -> QuadInstance {
    QuadInstance {
        bounds,
        clip_rect,
        corner_radii: [0.0; 4],
        bg_color: color,
        border_color: [0.0; 4],
        params: [0.0, 0.0, 4.0, 0.0],
        uv_rect: [0.0; 4],
    }
}

#[inline]
fn push_solid(out: &mut Vec<QuadInstance>, clip_rect: [f32; 4], bounds: [f32; 4], color: Color) {
    out.push(solid_quad(clip_rect, bounds, color.to_array()));
}

#[inline]
fn push_solid_arr(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    bounds: [f32; 4],
    color: [f32; 4],
) {
    out.push(solid_quad(clip_rect, bounds, color));
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{OrbitBotInput, OrbitMood, OrbitPlanetInput, OrbitPose};

    #[test]
    fn parallax_shifts_scene_and_physics_sparks_react_to_motion_and_stillness() {
        let bounds = Rect::new(0.0, 0.0, 1280.0, 820.0);
        let clip = [0.0, 0.0, 1280.0, 820.0];
        let accent = Color::rgb(0.4, 0.6, 1.0);
        let mut cache_a = Orbit25Cache::new();
        let mut cache_b = Orbit25Cache::new();
        let mut params_a = OrbitSceneParams {
            planets: Some(vec![OrbitPlanetInput {
                style: 0,
                ring: 0.72,
                base_angle: 0.5,
                base_scale: 1.0,
                focus_t: 0.0,
                hot_t: 0.0,
                dim_t: 0.0,
                activity_t: 0.0,
            }]),
            ..Default::default()
        };
        let mut params_b = params_a.clone();
        params_b.parallax = [0.8, -0.5];

        let mut quads_a = Vec::new();
        let mut quads_b = Vec::new();
        emit_orbit25_cached(
            &mut quads_a,
            &mut cache_a,
            clip,
            bounds,
            (1280.0, 820.0),
            1.0,
            1.0,
            0,
            true,
            accent,
            &params_a,
        );
        emit_orbit25_cached(
            &mut quads_b,
            &mut cache_b,
            clip,
            bounds,
            (1280.0, 820.0),
            1.0,
            1.0,
            0,
            true,
            accent,
            &params_b,
        );
        let pos_a: Vec<[f32; 4]> = quads_a.iter().map(|q| q.bounds).collect();
        let pos_b: Vec<[f32; 4]> = quads_b.iter().map(|q| q.bounds).collect();
        assert_ne!(pos_a, pos_b);

        params_a.forging = true;
        params_a.bots.push(OrbitBotInput {
            bot_idx: 0,
            palette_idx: 0,
            planet_idx: 0,
            host_is_roger: false,
            pose: OrbitPose::Orbit,
            mood: OrbitMood::Awake,
            sign: None,
            hovered: false,
            selected: false,
            hot_t: 0.0,
            lap_offset: None,
            slot_override: None,
            phase: None,
            tucked: false,
            effect: roger_core::OrbitBotEffect::None,
        });
        let mut spark_quads = Vec::new();
        emit_orbit25_cached(
            &mut spark_quads,
            &mut cache_a,
            clip,
            bounds,
            (1280.0, 820.0),
            1.0,
            1.0,
            1,
            true,
            accent,
            &params_a,
        );
        emit_orbit25_cached(
            &mut spark_quads,
            &mut cache_a,
            clip,
            bounds,
            (1280.0, 820.0),
            1.0,
            1.2,
            1,
            true,
            accent,
            &params_a,
        );
        assert!(!cache_a.sim_sparks.is_empty());

        params_a.is_still = true;
        emit_orbit25_cached(
            &mut spark_quads,
            &mut cache_a,
            clip,
            bounds,
            (1280.0, 820.0),
            1.0,
            1.4,
            1,
            true,
            accent,
            &params_a,
        );
        assert!(cache_a.sim_sparks.is_empty());
    }
}
