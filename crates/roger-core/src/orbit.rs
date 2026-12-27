use crate::Rect;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const ORBIT_TILT: f32 = 0.62;
pub const ORBIT_EDGE: f32 = 1.13;
pub const INNER_RING: f32 = 0.50;
pub const FIRST_ANGLE: f32 = 3.96;
pub const ORBIT_FILL_PLANETS: usize = 5;
pub const CROWDED_PLANETS: f32 = 6.0;
pub const PLANET_PIXEL: f32 = 2.6;
pub const BOT_PIXEL: f32 = 1.35;
pub const ROGER_PIXEL: f32 = 5.0;
pub const ROGER_RADIUS: f32 = 46.0;
pub const QUIET_REST: f32 = 0.62;
pub const QUIET_PACE: f32 = 0.4;
pub const QUIET_LAP_SCALE: f32 = 0.74;
pub const PLANET_STYLE_COUNT: usize = 10;
pub const PLANET_RADII: [i32; 10] = [11, 15, 15, 12, 11, 12, 13, 13, 11, 12];
pub const PLANET_TOP_GEAR: [f32; 10] = [0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0];
pub const PLANET_RINGED: [bool; 10] = [
    false, false, true, false, false, false, false, false, false, false,
];
pub const PLANET_NAMES: [&str; 5] = [
    "Pixel Fruit Shop",
    "Checkout API",
    "Delivery Map",
    "Stock Counter",
    "Brand Kit",
];

pub const FLIGHT_MS: u32 = 1500;
pub const FORGE_MS: u32 = 1250;
pub const ARRIVAL_MS: u32 = 2750;
pub const DEPARTURE_MS: u32 = 2200;
pub const ROBOT_TICK_MS: u32 = 180;
pub const ROGER_NOD_TICKS: u32 = 14;
pub const NOD_MS: u32 = ROBOT_TICK_MS * ROGER_NOD_TICKS;
const FORGE_SHARE: f32 = 1.25 / 2.75;
const FLY_HOME_SHARE: f32 = 1.5 / 2.2;
const WELD: [[u8; 3]; 2] = [[0xff, 0xb8, 0x40], [0x5c, 0xcf, 0xff]];
const BUILT: [[u8; 3]; 2] = [[0xff, 0xcf, 0x66], [0xff, 0xff, 0xff]];
const HOME: [[u8; 3]; 2] = [[0xea, 0xd2, 0x92], [0xff, 0xff, 0xff]];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrbitPose {
    Orbit,
    Park,
    Stand,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrbitMood {
    #[default]
    Awake,
    Asleep,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrbitSign {
    Decision,
    Plan,
    Permission,
    Review,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum OrbitBotEffect {
    #[default]
    None,
    Arriving(u16),
    Leaving(u16),
    Flying {
        from_planet: Option<usize>,
        from_pose: OrbitPose,
        from_slot: f32,
        from_lap: f32,
        permille: u16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSpark {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub rgb: [u8; 3],
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrbitPlanetInput {
    pub style: usize,
    pub ring: f32,
    pub base_angle: f32,
    #[serde(default = "default_one")]
    pub base_scale: f32,
    #[serde(default)]
    pub focus_t: f32,
    #[serde(default)]
    pub hot_t: f32,
    #[serde(default)]
    pub dim_t: f32,
    #[serde(default)]
    pub activity_t: f32,
}

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrbitBotInput {
    pub bot_idx: u8,
    #[serde(default)]
    pub palette_idx: u8,
    pub planet_idx: usize,
    #[serde(default)]
    pub host_is_roger: bool,
    pub pose: OrbitPose,
    #[serde(default)]
    pub mood: OrbitMood,
    pub sign: Option<OrbitSign>,
    pub hovered: bool,
    pub selected: bool,
    #[serde(default)]
    pub hot_t: f32,
    #[serde(default)]
    pub lap_offset: Option<f32>,
    #[serde(default)]
    pub slot_override: Option<f32>,
    #[serde(default)]
    pub phase: Option<f32>,
    #[serde(default)]
    pub tucked: bool,
    #[serde(default)]
    pub effect: OrbitBotEffect,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OrbitSceneParams {
    #[serde(default)]
    pub side_inset: f32,
    #[serde(default)]
    pub lifted_chrome: bool,
    #[serde(default)]
    pub focused_planet: Option<usize>,
    #[serde(default)]
    pub hovered_planet: Option<usize>,
    #[serde(default)]
    pub planets: Option<Vec<OrbitPlanetInput>>,
    #[serde(default)]
    pub bots: Vec<OrbitBotInput>,
    #[serde(default)]
    pub is_card_open: bool,
    #[serde(default)]
    pub is_quiet_light: bool,
    #[serde(default)]
    pub planet_count: usize,
    #[serde(default)]
    pub is_still: bool,
    #[serde(default)]
    pub turn: f32,
    #[serde(default)]
    pub parallax: [f32; 2],
    #[serde(default)]
    pub has_reply: bool,
    #[serde(default)]
    pub forging: bool,
    #[serde(default)]
    pub nod: u16,
    #[serde(default)]
    pub beat_tick: u32,
    #[serde(default)]
    pub flare: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct OrbitStageGeom {
    pub center_x: f32,
    pub center_y: f32,
    pub radius: f32,
    pub unit: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct OrbitPlanetGeom {
    pub spec_idx: usize,
    pub ring: f32,
    pub base_angle: f32,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub depth: f32,
    pub radius_px: f32,
    pub pixel: f32,
    pub light_x: f32,
    pub light_y: f32,
    pub spin: f32,
    pub focused: bool,
    pub focus_t: f32,
    pub hovered: bool,
    pub dim: f32,
    pub hot: f32,
    pub size: f32,
    pub activity: f32,
    pub active_bots: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct OrbitBotGeom {
    pub input_idx: usize,
    pub bot_idx: u8,
    pub palette_idx: u8,
    pub planet_idx: usize,
    pub host_is_roger: bool,
    pub pose: OrbitPose,
    pub mood: OrbitMood,
    pub sign: Option<OrbitSign>,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub depth: f32,
    pub pixel: f32,
    pub hit_size: f32,
    pub lap_angle: f32,
    pub slot: f32,
    pub host_x: f32,
    pub host_y: f32,
    pub host_scale: f32,
    pub host_depth: f32,
    pub host_radius: f32,
    pub host_gap: f32,
    pub host_dim: f32,
    pub hovered: bool,
    pub selected: bool,
    pub hot: f32,
    pub phase: f32,
    pub tucked: bool,
    pub is_forging: bool,
    pub is_flying: bool,
    pub going_home: bool,
    pub build_step: Option<u8>,
}

pub struct OrbitSceneGeom {
    pub stage: OrbitStageGeom,
    pub planets: Vec<OrbitPlanetGeom>,
    pub bots: Vec<OrbitBotGeom>,
    pub sparks: Vec<OrbitSpark>,
}

fn effective_dock_inset(side_inset: f32) -> f32 {
    if side_inset > 0.0 && side_inset < 200.0 {
        side_inset.max(300.0)
    } else {
        side_inset.max(0.0)
    }
}

pub fn compute_orbit_stage(bounds: Rect, side_inset: f32) -> OrbitStageGeom {
    compute_orbit_stage_ex(bounds, side_inset, false, false)
}

pub fn compute_orbit_stage_ex(
    bounds: Rect,
    side_inset: f32,
    lifted_chrome: bool,
    is_quiet_light: bool,
) -> OrbitStageGeom {
    let center_x = bounds.x + bounds.width * 0.5;
    let center_y = bounds.y + bounds.height * 0.5;
    let dock_inset = effective_dock_inset(side_inset);
    let half_w = (bounds.width * 0.5 - dock_inset - 14.0).max(bounds.width * 0.24);
    let max_r_x = half_w / ORBIT_EDGE;
    let chrome_v = if lifted_chrome { 165.0 } else { 122.0 };
    let half_h = if bounds.height >= 260.0 {
        (bounds.height * 0.5 - chrome_v).max(80.0)
    } else {
        bounds.height * 0.36
    };
    let max_r_y = half_h / ORBIT_TILT;
    let room = max_r_x.min(max_r_y);
    if is_quiet_light {
        let radius = (room * 0.8).clamp(110.0, 270.0);
        let unit = (radius / 330.0).clamp(0.55, 0.85);
        return OrbitStageGeom {
            center_x,
            center_y,
            radius,
            unit,
        };
    }
    let bottom_safe = if bounds.height >= 260.0 {
        92.0
    } else {
        bounds.height * 0.14
    };
    let bottom_room = (bounds.y + bounds.height - bottom_safe) - center_y;
    let max_r_bottom = (bottom_room - 24.0).max(60.0) / (ORBIT_TILT + 0.14);
    let radius = room.min(max_r_bottom).max(120.0);
    let unit = (radius / 370.0).clamp(0.62, 1.5);
    OrbitStageGeom {
        center_x,
        center_y,
        radius,
        unit,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn lap_point_for(
    host_x: f32,
    host_y: f32,
    host_scale: f32,
    host_depth: f32,
    host_radius: f32,
    host_gap: f32,
    unit: f32,
    slot: f32,
    angle: f32,
) -> (f32, f32, f32, f32) {
    let u = host_scale * unit;
    let reach = host_radius + (host_gap + slot * 3.0) * u;
    let (sin_a, cos_a) = angle.sin_cos();
    let x = cos_a * reach;
    let y = sin_a * reach * 0.34;
    let lean = 0.2;
    (
        host_x + x - y * lean,
        host_y + y + x * lean,
        host_scale * (1.0 + sin_a * 0.12),
        host_depth + sin_a * 0.05,
    )
}

#[derive(Clone, Copy)]
struct HostGeom {
    x: f32,
    y: f32,
    scale: f32,
    depth: f32,
    radius_px: f32,
    base_angle: f32,
    top_gear: f32,
    gap: f32,
    dim: f32,
}

fn host_geom_for(
    planets: &[OrbitPlanetGeom],
    stage: &OrbitStageGeom,
    planet_idx: Option<usize>,
) -> HostGeom {
    if let Some(p) = planet_idx.and_then(|idx| planets.get(idx)) {
        let style = p.spec_idx % PLANET_STYLE_COUNT;
        HostGeom {
            x: p.x,
            y: p.y,
            scale: p.scale,
            depth: p.depth,
            radius_px: p.radius_px,
            base_angle: p.base_angle,
            top_gear: PLANET_TOP_GEAR[style],
            gap: if PLANET_RINGED[style] { 12.0 } else { 8.0 },
            dim: p.dim,
        }
    } else {
        HostGeom {
            x: stage.center_x,
            y: stage.center_y,
            scale: 1.0,
            depth: 0.0,
            radius_px: ROGER_RADIUS * stage.unit,
            base_angle: 0.0,
            top_gear: 0.0,
            gap: 12.0,
            dim: 0.0,
        }
    }
}

fn park_side_int(slot: usize) -> f32 {
    let side_mag = slot.div_ceil(2) as f32;
    if slot % 2 == 1 {
        side_mag
    } else {
        -side_mag
    }
}

fn park_side(slot: f32) -> f32 {
    let s = slot.max(0.0);
    let lo = s.floor() as usize;
    let hi = s.ceil() as usize;
    let frac = s - lo as f32;
    let a = park_side_int(lo);
    let b = park_side_int(hi);
    a + (b - a) * frac
}

#[allow(clippy::too_many_arguments)]
fn bot_slot_place(
    host: HostGeom,
    pose: OrbitPose,
    slot: f32,
    lap_offset: f32,
    phase: f32,
    time_sec: f32,
    unit: f32,
    is_still: bool,
    quiet_lap_scale: f32,
) -> (BotPlace, f32) {
    let u = host.scale * unit;
    match pose {
        OrbitPose::Orbit => {
            let lap = if is_still {
                lap_offset
            } else {
                time_sec * 0.025 + host.base_angle * 2.0 + lap_offset
            };
            let (bx, by, bs, bd) = lap_point_for(
                host.x,
                host.y,
                host.scale,
                host.depth,
                host.radius_px,
                host.gap,
                unit,
                slot,
                lap,
            );
            (
                BotPlace {
                    x: bx,
                    y: by,
                    scale: bs * quiet_lap_scale,
                    depth: bd,
                },
                lap,
            )
        }
        OrbitPose::Park => {
            let bob = if is_still {
                0.0
            } else {
                (time_sec * 0.08 + phase).sin() * 1.2 * u
            };
            let side = park_side(slot);
            let bx = host.x + side * 28.0 * u;
            let by = host.y - host.radius_px - (host.top_gear * 2.6 + 21.0) * u + bob;
            (
                BotPlace {
                    x: bx,
                    y: by,
                    scale: host.scale * 0.96,
                    depth: host.depth + 0.06,
                },
                0.0,
            )
        }
        OrbitPose::Stand => {
            let stand_angle = -0.55 - slot * 0.75;
            let (sin_s, cos_s) = stand_angle.sin_cos();
            let bx = host.x + sin_s * (host.radius_px + 11.0 * u);
            let by = host.y - cos_s * (host.radius_px + 12.0 * u);
            (
                BotPlace {
                    x: bx,
                    y: by,
                    scale: host.scale,
                    depth: host.depth - 0.01,
                },
                0.0,
            )
        }
    }
}

pub fn compute_orbit_scene(
    bounds: Rect,
    time_sec: f32,
    params: &OrbitSceneParams,
) -> OrbitSceneGeom {
    let time_sec = if params.is_still { 0.0 } else { time_sec };
    let stage = compute_orbit_stage_ex(
        bounds,
        params.side_inset,
        params.lifted_chrome,
        params.is_quiet_light,
    );

    let default_planets: Vec<OrbitPlanetInput>;
    let planet_inputs: &[OrbitPlanetInput] = if let Some(list) = params.planets.as_deref() {
        list
    } else {
        let count = if params.planet_count == 0 {
            5
        } else {
            params.planet_count.clamp(1, 5)
        };
        let step_mult = if count % 2 == 1 && count > 3 {
            2.0
        } else {
            1.0
        };
        let step = (step_mult * TAU) / count as f32;
        default_planets = (0..count)
            .map(|i| OrbitPlanetInput {
                style: i,
                ring: if count == 1 {
                    0.75
                } else {
                    INNER_RING + (1.0 - INNER_RING) * (i as f32) / ((count - 1) as f32)
                },
                base_angle: FIRST_ANGLE + (i as f32) * step,
                base_scale: (CROWDED_PLANETS / count as f32).min(1.0),
                focus_t: if params.focused_planet == Some(i) {
                    1.0
                } else {
                    0.0
                },
                hot_t: if params.focused_planet == Some(i) || params.hovered_planet == Some(i) {
                    1.0
                } else {
                    0.0
                },
                dim_t: match params.focused_planet {
                    Some(fp) if fp != i => 1.0,
                    _ => 0.0,
                },
                activity_t: 0.0,
            })
            .collect();
        &default_planets
    };

    let active_planet_count = planet_inputs.len();
    let mut active_per_planet = vec![0u8; active_planet_count];
    let mut needs_you_per_planet = vec![false; active_planet_count];
    let mut hovered_bot_planet: Option<usize> = None;

    for b in &params.bots {
        if b.host_is_roger || active_planet_count == 0 {
            continue;
        }
        let p = b.planet_idx % active_planet_count;
        if b.pose == OrbitPose::Orbit && !matches!(b.effect, OrbitBotEffect::Leaving(_)) {
            active_per_planet[p] = active_per_planet[p].saturating_add(1);
        }
        if b.sign.is_some() {
            needs_you_per_planet[p] = true;
        }
        if b.hovered {
            hovered_bot_planet = Some(p);
        }
    }

    let focused_planet = params.focused_planet.filter(|&fp| fp < active_planet_count);
    let parallax_x = if params.is_still {
        0.0
    } else {
        params.parallax[0]
    };

    let planets: Vec<OrbitPlanetGeom> = planet_inputs
        .iter()
        .enumerate()
        .map(|(i, p_in)| {
            let style = p_in.style % PLANET_STYLE_COUNT;
            let angle = p_in.base_angle + time_sec * 0.0008 + params.turn;
            let (sin_a, cos_a) = angle.sin_cos();
            let across = cos_a * p_in.ring;
            let near = sin_a * p_in.ring;
            let x = stage.center_x + across * stage.radius - parallax_x * near * 5.0;
            let mut y = stage.center_y + near * stage.radius * ORBIT_TILT;
            let focused = focused_planet == Some(i);
            let hovered = params.hovered_planet == Some(i) || hovered_bot_planet == Some(i);
            let focus_t = if params.planets.is_some() {
                p_in.focus_t.clamp(0.0, 1.0)
            } else if focused {
                1.0
            } else {
                0.0
            };
            let hot = if params.planets.is_some() {
                p_in.hot_t.max(if focused || hovered { 1.0 } else { 0.0 })
            } else if focused || hovered {
                1.0
            } else {
                0.0
            };
            let dim = if params.planets.is_some() {
                p_in.dim_t.clamp(0.0, 1.0)
            } else if let Some(fp) = focused_planet {
                if fp == i { 0.0 } else { 1.0 }
            } else if params.is_quiet_light && !hovered && !needs_you_per_planet[i] {
                QUIET_REST
            } else {
                0.0
            };
            let base_scale = (1.0 + near * 0.24) * p_in.base_scale;
            let p_scale = base_scale + (base_scale * 1.35 - base_scale) * focus_t;
            let depth = near + focus_t * 4.0;
            let pixel = (PLANET_PIXEL * stage.unit * p_scale).max(1.0);
            let radius_px = PLANET_RADII[style] as f32 * pixel;
            if focused && focus_t >= 0.99 {
                let max_y = bounds.y + bounds.height - 92.0 - radius_px - 26.0;
                let min_y = bounds.y + 56.0 + radius_px + 12.0;
                y = y.min(max_y).max(min_y.min(max_y));
            }
            let lx = stage.center_x - x;
            let ly = stage.center_y - y - radius_px * 0.5;
            let reach = lx.hypot(ly).max(1.0);
            let activity = if params.planets.is_some() && p_in.activity_t > 0.0 {
                p_in.activity_t.clamp(0.0, 1.0)
            } else {
                (f32::from(active_per_planet[i]) * 0.5).min(1.0)
            };
            OrbitPlanetGeom {
                spec_idx: style,
                ring: p_in.ring,
                base_angle: p_in.base_angle,
                x,
                y,
                scale: p_scale,
                depth,
                radius_px,
                pixel,
                light_x: lx / reach,
                light_y: ly / reach,
                spin: p_in.base_angle * 9.0 + time_sec * 0.06,
                focused,
                focus_t,
                hovered,
                dim,
                hot,
                size: p_in.base_scale,
                activity,
                active_bots: active_per_planet[i],
            }
        })
        .collect();

    let host_buckets = active_planet_count + 1;
    let mut orbit_totals = vec![0usize; host_buckets];
    for b in &params.bots {
        if b.pose == OrbitPose::Orbit && !matches!(b.effect, OrbitBotEffect::Leaving(_)) {
            let bucket = if b.host_is_roger || active_planet_count == 0 {
                active_planet_count
            } else {
                b.planet_idx % active_planet_count
            };
            orbit_totals[bucket] += 1;
        }
    }
    let mut orbit_seen = vec![0usize; host_buckets];
    let mut pose_slots = vec![[0usize; 4]; host_buckets];
    let mut bots = Vec::with_capacity(params.bots.len());
    let mut sparks = Vec::new();
    let quiet_lap_scale = if params.is_quiet_light {
        QUIET_LAP_SCALE
    } else {
        1.0
    };

    for (input_idx, b) in params.bots.iter().enumerate() {
        let host_is_roger = b.host_is_roger || active_planet_count == 0;
        let p_idx = if host_is_roger {
            0
        } else {
            b.planet_idx % active_planet_count
        };
        let bucket = if host_is_roger {
            active_planet_count
        } else {
            p_idx
        };
        let host = host_geom_for(&planets, &stage, (!host_is_roger).then_some(p_idx));
        let leaving = matches!(b.effect, OrbitBotEffect::Leaving(_));
        let pose_idx = if leaving {
            3
        } else {
            match b.pose {
                OrbitPose::Orbit => 0,
                OrbitPose::Park => 1,
                OrbitPose::Stand => 2,
            }
        };
        let raw_slot = pose_slots[bucket][pose_idx];
        pose_slots[bucket][pose_idx] += 1;
        let slot = b.slot_override.unwrap_or(raw_slot as f32);
        let phase = b.phase.unwrap_or((b.bot_idx as f32) * 1.37);

        let default_lap_offset = if b.pose == OrbitPose::Orbit && !leaving {
            let crew_i = orbit_seen[bucket];
            orbit_seen[bucket] += 1;
            let total_crew = orbit_totals[bucket].max(1);
            // why: a still robot on the far side would stay hidden behind its planet.
            if params.is_still {
                (crew_i as f32 + 0.5) / (total_crew as f32 + 0.5) * PI
            } else {
                (crew_i as f32 / total_crew as f32) * TAU
            }
        } else {
            0.0
        };
        let lap_offset = b.lap_offset.unwrap_or(default_lap_offset);

        let (slot_at, lap_angle) = bot_slot_place(
            host,
            b.pose,
            slot,
            lap_offset,
            phase,
            time_sec,
            stage.unit,
            params.is_still,
            quiet_lap_scale,
        );

        let Some(applied) = apply_effect(
            b.effect,
            slot_at,
            &planets,
            &stage,
            phase,
            time_sec,
            params.is_still,
            quiet_lap_scale,
            &mut sparks,
        ) else {
            continue;
        };

        let BotPlace {
            x,
            y,
            scale: b_scale,
            depth: b_depth,
        } = applied.place;

        let pixel = (BOT_PIXEL * stage.unit * b_scale).max(1.0);
        let hit_size = (15.0 * pixel).max(28.0);
        let hot = b.hot_t.max(if b.hovered || b.selected { 1.0 } else { 0.0 });

        bots.push(OrbitBotGeom {
            input_idx,
            bot_idx: b.bot_idx,
            palette_idx: b.palette_idx,
            planet_idx: p_idx,
            host_is_roger,
            pose: b.pose,
            mood: b.mood,
            sign: b.sign,
            x,
            y,
            scale: b_scale,
            depth: b_depth,
            pixel,
            hit_size,
            lap_angle,
            slot,
            host_x: host.x,
            host_y: host.y,
            host_scale: host.scale,
            host_depth: host.depth,
            host_radius: host.radius_px,
            host_gap: host.gap,
            host_dim: host.dim,
            hovered: b.hovered,
            selected: b.selected,
            hot,
            phase,
            tucked: b.tucked,
            is_forging: applied.is_forging,
            is_flying: applied.is_flying,
            going_home: applied.going_home,
            build_step: applied.build_step,
        });
    }

    if params.forging && !params.is_still {
        let above = stage.center_y - 50.0 * stage.unit;
        weld(&mut sparks, stage.center_x, above, stage.unit, time_sec);
    }

    OrbitSceneGeom {
        stage,
        planets,
        bots,
        sparks,
    }
}

#[derive(Clone, Copy)]
struct BotPlace {
    x: f32,
    y: f32,
    scale: f32,
    depth: f32,
}

struct AppliedEffect {
    place: BotPlace,
    is_forging: bool,
    is_flying: bool,
    going_home: bool,
    build_step: Option<u8>,
}

#[allow(clippy::too_many_arguments)]
fn apply_effect(
    effect: OrbitBotEffect,
    slot: BotPlace,
    planets: &[OrbitPlanetGeom],
    stage: &OrbitStageGeom,
    phase: f32,
    time_sec: f32,
    is_still: bool,
    quiet_lap_scale: f32,
    sparks: &mut Vec<OrbitSpark>,
) -> Option<AppliedEffect> {
    let unit = stage.unit;
    match effect {
        OrbitBotEffect::None => Some(AppliedEffect {
            place: slot,
            is_forging: false,
            is_flying: false,
            going_home: false,
            build_step: None,
        }),
        OrbitBotEffect::Arriving(permille) => {
            let t = f32::from(permille.min(1000)) / 1000.0;
            let bench = BotPlace {
                x: stage.center_x,
                y: stage.center_y - 62.0 * unit,
                scale: 1.0,
                depth: 0.03,
            };
            if t < FORGE_SHARE {
                let built = t / FORGE_SHARE;
                let step = ((built * 16.0).floor() as i32).clamp(0, 15) as u8;
                if !is_still {
                    weld(sparks, bench.x, bench.y + 8.0 * unit, unit, time_sec);
                }
                return Some(AppliedEffect {
                    place: BotPlace {
                        scale: ((built * 6.0).ceil() / 6.0).max(0.2),
                        ..bench
                    },
                    is_forging: true,
                    is_flying: false,
                    going_home: false,
                    build_step: Some(step),
                });
            }
            let flown = (t - FORGE_SHARE) / (1.0 - FORGE_SHARE);
            if !is_still {
                burst(sparks, bench.x, bench.y, unit, flown * 2.0, BUILT);
            }
            Some(AppliedEffect {
                place: flight(bench, slot, flown, unit),
                is_forging: false,
                is_flying: permille < 1000,
                going_home: false,
                build_step: None,
            })
        }
        OrbitBotEffect::Leaving(permille) => {
            let t = f32::from(permille.min(1000)) / 1000.0;
            let roger = BotPlace {
                x: stage.center_x,
                y: stage.center_y,
                scale: 0.7,
                depth: 0.02,
            };
            if t < FLY_HOME_SHARE {
                return Some(AppliedEffect {
                    place: flight(slot, roger, t / FLY_HOME_SHARE, unit),
                    is_forging: false,
                    is_flying: true,
                    going_home: true,
                    build_step: None,
                });
            }
            if !is_still {
                let age = (t - FLY_HOME_SHARE) / (1.0 - FLY_HOME_SHARE);
                burst(sparks, roger.x, roger.y, unit, age, HOME);
            }
            None
        }
        OrbitBotEffect::Flying {
            from_planet,
            from_pose,
            from_slot,
            from_lap,
            permille,
        } => {
            let t = f32::from(permille.min(1000)) / 1000.0;
            if is_still || permille >= 1000 {
                return Some(AppliedEffect {
                    place: slot,
                    is_forging: false,
                    is_flying: false,
                    going_home: false,
                    build_step: None,
                });
            }
            let from_host = host_geom_for(planets, stage, from_planet);
            let (from_place, _) = bot_slot_place(
                from_host,
                from_pose,
                from_slot,
                from_lap,
                phase,
                time_sec,
                unit,
                is_still,
                quiet_lap_scale,
            );
            Some(AppliedEffect {
                place: flight(from_place, slot, t, unit),
                is_forging: false,
                is_flying: true,
                going_home: false,
                build_step: None,
            })
        }
    }
}

fn flight(from: BotPlace, to: BotPlace, t: f32, unit: f32) -> BotPlace {
    let k = if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    };
    let mix = |a: f32, b: f32| a + (b - a) * k;
    let lift_sin = (PI * k).sin();
    let lift = lift_sin * ((to.x - from.x).hypot(to.y - from.y) * 0.28).min(90.0 * unit);
    BotPlace {
        x: mix(from.x, to.x),
        y: mix(from.y, to.y) - lift,
        scale: mix(from.scale, to.scale),
        depth: mix(from.depth, to.depth) + lift_sin,
    }
}

fn scatter(seed: f32) -> f32 {
    (seed.sin() * 43758.547).rem_euclid(1.0)
}

fn weld(sparks: &mut Vec<OrbitSpark>, x: f32, y: f32, unit: f32, time_sec: f32) {
    for i in 0..10_u8 {
        let turn = time_sec * 2.2 + f32::from(i) / 10.0;
        let age = turn.rem_euclid(1.0);
        let angle = scatter(f32::from(i) * 12.9898 + turn.floor()) * TAU;
        sparks.push(OrbitSpark {
            x: x + angle.cos() * age * 22.0 * unit,
            y: y + (angle.sin() * age * 12.0 + age * age * 14.0) * unit,
            size: 2.0 * unit,
            rgb: WELD[usize::from(i % 2)],
            alpha: 1.0 - age,
        });
    }
}

fn burst(sparks: &mut Vec<OrbitSpark>, x: f32, y: f32, unit: f32, age: f32, rgb: [[u8; 3]; 2]) {
    if age >= 1.0 {
        return;
    }
    for i in 0..26_u8 {
        let angle = scatter(f32::from(i) * 7.13) * TAU;
        let reach = (18.0 + scatter(f32::from(i) * 3.71) * 44.0) * age;
        sparks.push(OrbitSpark {
            x: x + angle.cos() * reach * unit,
            y: y + (angle.sin() * reach - 18.0 * age + 24.0 * age * age) * unit,
            size: if i % 5 < 2 { 3.0 } else { 2.0 } * unit,
            rgb: rgb[usize::from(i % 2)],
            alpha: 1.0 - age,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(bot_idx: u8, planet_idx: usize, pose: OrbitPose) -> OrbitBotInput {
        OrbitBotInput {
            bot_idx,
            palette_idx: bot_idx % 10,
            planet_idx,
            host_is_roger: false,
            pose,
            mood: OrbitMood::Awake,
            sign: None,
            hovered: false,
            selected: false,
            hot_t: 0.0,
            lap_offset: None,
            slot_override: None,
            phase: None,
            tucked: false,
            effect: OrbitBotEffect::None,
        }
    }

    #[test]
    fn orbit_stage_keeps_bottom_planet_label_above_launcher_pill_at_all_viewports() {
        let viewports = [
            Rect::new(0.0, 0.0, 1012.0, 650.0),
            Rect::new(0.0, 0.0, 1268.0, 770.0),
            Rect::new(0.0, 0.0, 1428.0, 850.0),
        ];
        for bounds in viewports {
            for side_inset in [0.0_f32, 142.0_f32] {
                let params = OrbitSceneParams {
                    side_inset,
                    ..OrbitSceneParams::default()
                };
                let scene = compute_orbit_scene(bounds, 1.2, &params);
                let launcher_top = bounds.y + bounds.height - 74.0;
                for p in &scene.planets {
                    let label_bottom = p.y + p.radius_px + 20.0;
                    assert!(
                        launcher_top - label_bottom >= 18.0,
                        "planet {} clipped at {:?} (inset {}): label_bottom={} launcher_top={}",
                        p.spec_idx,
                        bounds,
                        side_inset,
                        label_bottom,
                        launcher_top
                    );
                }
            }
        }
    }

    #[test]
    fn focused_bottom_planet_clamps_above_launcher_pill() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let params = OrbitSceneParams {
            side_inset: 142.0,
            focused_planet: Some(4),
            ..OrbitSceneParams::default()
        };
        let scene = compute_orbit_scene(bounds, 1.2, &params);
        let p4 = scene.planets[4];
        assert!(p4.focused);
        assert!(p4.y + p4.radius_px + 26.0 <= bounds.y + bounds.height - 92.0 + 0.01);
    }

    #[test]
    fn a_still_orbit_keeps_every_circling_robot_in_front_whatever_the_time() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let params = OrbitSceneParams {
            bots: (0..4).map(|i| bot(i, 0, OrbitPose::Orbit)).collect(),
            is_still: true,
            ..OrbitSceneParams::default()
        };
        let places = |time| {
            let scene = compute_orbit_scene(bounds, time, &params);
            let planet = scene.planets[0].y;
            assert!(scene.bots.iter().all(|b| b.y > planet - 20.0));
            assert!(scene.bots.iter().all(|b| b.lap_angle.sin() > 0.0));
            scene.bots.iter().map(|b| (b.x, b.y)).collect::<Vec<_>>()
        };
        assert_eq!(places(0.0), places(7.3));
    }

    #[test]
    fn a_new_robot_is_built_above_roger_and_a_merged_one_flies_home() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let scene = |effect| {
            let mut b = bot(0, 0, OrbitPose::Orbit);
            b.effect = effect;
            let params = OrbitSceneParams {
                bots: vec![b],
                ..OrbitSceneParams::default()
            };
            compute_orbit_scene(bounds, 1.0, &params)
        };
        let settled = scene(OrbitBotEffect::None);
        assert!(settled.sparks.is_empty());

        let building = scene(OrbitBotEffect::Arriving(100));
        assert_eq!(building.bots[0].x, building.stage.center_x);
        assert!(building.bots[0].y < building.stage.center_y);
        assert!(building.bots[0].is_forging);
        assert!(building.bots[0].build_step.is_some());
        assert!(!building.sparks.is_empty());

        let landed = scene(OrbitBotEffect::Arriving(1000));
        assert!((landed.bots[0].x - settled.bots[0].x).abs() < 0.01);
        assert!(landed.sparks.is_empty());

        assert_eq!(scene(OrbitBotEffect::Leaving(100)).bots.len(), 1);
        let bursting = scene(OrbitBotEffect::Leaving(800));
        assert!(bursting.bots.is_empty() && !bursting.sparks.is_empty());
        let gone = scene(OrbitBotEffect::Leaving(1000));
        assert!(gone.bots.is_empty() && gone.sparks.is_empty());

        let mut dispatching = OrbitSceneParams {
            forging: true,
            ..OrbitSceneParams::default()
        };
        assert!(!compute_orbit_scene(bounds, 1.0, &dispatching)
            .sparks
            .is_empty());
        dispatching.is_still = true;
        assert!(compute_orbit_scene(bounds, 1.0, &dispatching)
            .sparks
            .is_empty());
    }

    #[test]
    fn flying_robot_arcs_between_planets_and_poses() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let mut b = bot(0, 1, OrbitPose::Park);
        b.effect = OrbitBotEffect::Flying {
            from_planet: Some(0),
            from_pose: OrbitPose::Orbit,
            from_slot: 0.0,
            from_lap: 0.0,
            permille: 500,
        };
        let mid = compute_orbit_scene(
            bounds,
            1.0,
            &OrbitSceneParams {
                bots: vec![b.clone()],
                ..OrbitSceneParams::default()
            },
        );
        assert!(mid.bots[0].is_flying);
        assert!(mid.bots[0].depth > 0.5);
        b.effect = OrbitBotEffect::None;
        let end = compute_orbit_scene(
            bounds,
            1.0,
            &OrbitSceneParams {
                bots: vec![b],
                ..OrbitSceneParams::default()
            },
        );
        assert!((mid.bots[0].x - end.bots[0].x).hypot(mid.bots[0].y - end.bots[0].y) > 40.0);
    }

    #[test]
    fn single_planet_mode_routes_all_bots_to_planet_zero() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let params = OrbitSceneParams {
            bots: (0..3).map(|i| bot(i, usize::from(i), OrbitPose::Orbit)).collect(),
            side_inset: 142.0,
            planet_count: 1,
            ..OrbitSceneParams::default()
        };
        let scene = compute_orbit_scene(bounds, 0.0, &params);
        assert_eq!(scene.planets.len(), 1);
        assert_eq!(scene.planets[0].spec_idx, 0);
        assert!((scene.planets[0].ring - 0.75).abs() < 1e-5);
        assert!((scene.planets[0].base_angle - FIRST_ANGLE).abs() < 1e-5);
        assert!(!scene.bots.is_empty());
        assert!(scene.bots.iter().all(|b| b.planet_idx == 0));
    }

    #[test]
    fn empty_planet_list_places_bots_around_roger() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let mut b = bot(0, 0, OrbitPose::Orbit);
        b.host_is_roger = true;
        let scene = compute_orbit_scene(
            bounds,
            0.0,
            &OrbitSceneParams {
                planets: Some(Vec::new()),
                bots: vec![b],
                ..OrbitSceneParams::default()
            },
        );
        assert!(scene.planets.is_empty());
        assert_eq!(scene.bots.len(), 1);
        assert!(scene.bots[0].host_is_roger);
        assert!((scene.bots[0].host_x - scene.stage.center_x).abs() < 0.01);
    }
}
