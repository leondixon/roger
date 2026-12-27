use crate::Rect;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const ORBIT_TILT: f32 = 0.62;
pub const ORBIT_EDGE: f32 = 1.13;
pub const INNER_RING: f32 = 0.50;
pub const FIRST_ANGLE: f32 = 3.96;
pub const PLANET_PIXEL: f32 = 2.6;
pub const BOT_PIXEL: f32 = 1.35;
pub const ROGER_PIXEL: f32 = 4.8;
pub const PLANET_RADII: [i32; 5] = [11, 15, 15, 12, 11];
pub const PLANET_TOP_GEAR: [f32; 5] = [0.0, 0.0, 3.0, 0.0, 0.0];
pub const PLANET_RINGED: [bool; 5] = [false, false, true, false, false];
pub const PLANET_NAMES: [&str; 5] = [
    "Pixel Fruit Shop",
    "Checkout API",
    "Delivery Map",
    "Stock Counter",
    "Brand Kit",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrbitPose {
    Orbit,
    Park,
    Stand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrbitSign {
    Decision,
    Plan,
    Permission,
    Review,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrbitBotEffect {
    #[default]
    None,
    Arriving(u16),
    Leaving(u16),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSpark {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub rgb: [u8; 3],
    pub alpha: f32,
}

pub const ARRIVAL_MS: u32 = 2750;
pub const DEPARTURE_MS: u32 = 2200;
pub const NOD_MS: u32 = 700;
const FORGE_SHARE: f32 = 1.25 / 2.75;
const FLY_HOME_SHARE: f32 = 1.5 / 2.2;
const WELD: [[u8; 3]; 2] = [[0xff, 0xb8, 0x40], [0x5c, 0xcf, 0xff]];
const BUILT: [[u8; 3]; 2] = [[0xff, 0xcf, 0x66], [0xff, 0xff, 0xff]];
const HOME: [[u8; 3]; 2] = [[0xea, 0xd2, 0x92], [0xff, 0xff, 0xff]];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrbitBotInput {
    pub bot_idx: u8,
    #[serde(default)]
    pub palette_idx: u8,
    pub planet_idx: usize,
    pub pose: OrbitPose,
    pub sign: Option<OrbitSign>,
    pub hovered: bool,
    pub selected: bool,
    #[serde(default)]
    pub effect: OrbitBotEffect,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OrbitSceneParams {
    #[serde(default)]
    pub side_inset: f32,
    #[serde(default)]
    pub focused_planet: Option<usize>,
    #[serde(default)]
    pub hovered_planet: Option<usize>,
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
    pub has_reply: bool,
    #[serde(default)]
    pub forging: bool,
    #[serde(default)]
    pub nod: u16,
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
    pub hovered: bool,
    pub dim: f32,
    pub hot: f32,
    pub active_bots: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct OrbitBotGeom {
    pub input_idx: usize,
    pub bot_idx: u8,
    pub palette_idx: u8,
    pub planet_idx: usize,
    pub pose: OrbitPose,
    pub sign: Option<OrbitSign>,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub depth: f32,
    pub pixel: f32,
    pub hit_size: f32,
    pub lap_angle: f32,
    pub slot: usize,
    pub host_x: f32,
    pub host_y: f32,
    pub host_scale: f32,
    pub host_depth: f32,
    pub host_radius: f32,
    pub host_gap: f32,
    pub host_dim: f32,
    pub hovered: bool,
    pub selected: bool,
    pub phase: f32,
}

pub struct OrbitSceneGeom {
    pub stage: OrbitStageGeom,
    pub planets: Vec<OrbitPlanetGeom>,
    pub bots: Vec<OrbitBotGeom>,
    pub sparks: Vec<OrbitSpark>,
}

fn effective_dock_inset(side_inset: f32) -> f32 {
    if side_inset > 0.0 {
        side_inset.max(300.0)
    } else {
        0.0
    }
}

pub fn compute_orbit_stage(bounds: Rect, side_inset: f32) -> OrbitStageGeom {
    let center_x = bounds.x + bounds.width * 0.5;
    let center_y = bounds.y + bounds.height * 0.5;
    let dock_inset = effective_dock_inset(side_inset);
    let half_w = (bounds.width * 0.5 - dock_inset - 14.0).max(bounds.width * 0.24);
    let max_r_x = half_w / ORBIT_EDGE;
    let half_h = if bounds.height >= 260.0 {
        (bounds.height * 0.5 - 122.0).max(80.0)
    } else {
        bounds.height * 0.36
    };
    let max_r_y = half_h / ORBIT_TILT;
    let bottom_safe = if bounds.height >= 260.0 {
        92.0
    } else {
        bounds.height * 0.14
    };
    let bottom_room = (bounds.y + bounds.height - bottom_safe) - center_y;
    let max_r_bottom = (bottom_room - 24.0).max(60.0) / (ORBIT_TILT + 0.14);
    let radius = max_r_x.min(max_r_y).min(max_r_bottom).max(120.0);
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
    slot: usize,
    angle: f32,
) -> (f32, f32, f32, f32) {
    let u = host_scale * unit;
    let reach = host_radius + (host_gap + slot as f32 * 3.0) * u;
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

pub fn compute_orbit_scene(
    bounds: Rect,
    time_sec: f32,
    params: &OrbitSceneParams,
) -> OrbitSceneGeom {
    let time_sec = if params.is_still { 0.0 } else { time_sec };
    let mut stage = compute_orbit_stage(bounds, params.side_inset);
    if params.is_quiet_light {
        let half_w = (bounds.width * 0.5 - effective_dock_inset(params.side_inset) - 14.0)
            .max(bounds.width * 0.24);
        let half_h = if bounds.height >= 260.0 {
            (bounds.height * 0.5 - 122.0).max(80.0)
        } else {
            bounds.height * 0.36
        };
        let room = (half_w / ORBIT_EDGE).min(half_h / ORBIT_TILT);
        let quiet_radius = (room * 0.8).clamp(110.0, 270.0).min(stage.radius);
        stage.radius = quiet_radius;
        stage.unit = (quiet_radius / 330.0).clamp(0.55, 0.85);
    }

    let active_planet_count = if params.planet_count == 0 {
        5
    } else {
        params.planet_count.clamp(1, 5)
    };

    let mut active_per_planet = [0u8; 5];
    let mut hovered_bot_planet: Option<usize> = None;
    for b in &params.bots {
        let p = b.planet_idx % active_planet_count;
        if b.pose == OrbitPose::Orbit {
            active_per_planet[p] = active_per_planet[p].saturating_add(1);
        }
        if b.hovered {
            hovered_bot_planet = Some(p);
        }
    }

    let focused_planet = params.focused_planet.filter(|&fp| fp < active_planet_count);
    let step_mult = if active_planet_count % 2 == 1 && active_planet_count > 3 {
        2.0
    } else {
        1.0
    };
    let step = (step_mult * TAU) / active_planet_count as f32;
    let drift_rate = if params.is_quiet_light { 0.001 } else { 0.0025 };
    let planets: Vec<OrbitPlanetGeom> = (0..active_planet_count)
        .map(|i| {
            let ring = if active_planet_count == 1 {
                0.75
            } else {
                INNER_RING + (1.0 - INNER_RING) * (i as f32) / ((active_planet_count - 1) as f32)
            };
            let base_angle = FIRST_ANGLE + (i as f32) * step;
            let angle = base_angle + time_sec * drift_rate + params.turn;
            let (sin_a, cos_a) = angle.sin_cos();
            let across = cos_a * ring;
            let near = sin_a * ring;
            let x = stage.center_x + across * stage.radius;
            let mut y = stage.center_y + near * stage.radius * ORBIT_TILT;
            let focused = focused_planet == Some(i);
            let hovered = params.hovered_planet == Some(i) || hovered_bot_planet == Some(i);
            let base_scale = 1.0 + near * 0.24;
            let p_scale = if focused {
                base_scale * 1.35
            } else {
                base_scale
            };
            let depth = near + if focused { 4.0 } else { 0.0 };
            let dim = match focused_planet {
                Some(fp) if fp != i => 1.0,
                _ => 0.0,
            };
            let hot = if focused || hovered { 1.0 } else { 0.0 };
            let pixel = (PLANET_PIXEL * stage.unit * p_scale).max(1.0);
            let radius_px = PLANET_RADII[i] as f32 * pixel;
            if focused {
                let max_y = bounds.y + bounds.height - 92.0 - radius_px - 26.0;
                let min_y = bounds.y + 56.0 + radius_px + 12.0;
                y = y.min(max_y).max(min_y.min(max_y));
            }
            let lx = stage.center_x - x;
            let ly = stage.center_y - y - radius_px * 0.5;
            let reach = lx.hypot(ly).max(1.0);
            OrbitPlanetGeom {
                spec_idx: i,
                ring,
                base_angle,
                x,
                y,
                scale: p_scale,
                depth,
                radius_px,
                pixel,
                light_x: lx / reach,
                light_y: ly / reach,
                spin: base_angle * 9.0 + time_sec * 0.20,
                focused,
                hovered,
                dim,
                hot,
                active_bots: active_per_planet[i],
            }
        })
        .collect();

    let mut orbit_totals = [0usize; 5];
    for b in &params.bots {
        if b.pose == OrbitPose::Orbit {
            orbit_totals[b.planet_idx % active_planet_count] += 1;
        }
    }
    let mut orbit_seen = [0usize; 5];
    let mut pose_slots = [[0usize; 3]; 5];
    let mut bots = Vec::with_capacity(params.bots.len());
    let mut sparks = Vec::new();
    let quiet_lap_scale = if params.is_quiet_light { 0.74 } else { 1.0 };

    for (input_idx, b) in params.bots.iter().enumerate() {
        let p_idx = b.planet_idx % active_planet_count;
        let host = planets[p_idx];
        let pose_idx = match b.pose {
            OrbitPose::Orbit => 0,
            OrbitPose::Park => 1,
            OrbitPose::Stand => 2,
        };
        let slot = pose_slots[p_idx][pose_idx];
        pose_slots[p_idx][pose_idx] += 1;
        let u = host.scale * stage.unit;
        let phase = (b.bot_idx as f32) * 1.37;
        let host_gap = if PLANET_RINGED[p_idx] { 12.0 } else { 8.0 };

        let (x, y, b_scale, b_depth, lap_angle) = match b.pose {
            OrbitPose::Orbit => {
                let crew_i = orbit_seen[p_idx];
                orbit_seen[p_idx] += 1;
                let total_crew = orbit_totals[p_idx].max(1);
                // why: a still robot on the far side would stay hidden behind its planet.
                let lap = if params.is_still {
                    (crew_i as f32 + 0.5) / (total_crew as f32 + 0.5) * PI
                } else {
                    let lap_offset = (crew_i as f32 / total_crew as f32) * TAU;
                    time_sec * 0.52 + host.base_angle * 2.0 + lap_offset
                };
                let (bx, by, bs, bd) = lap_point_for(
                    host.x,
                    host.y,
                    host.scale,
                    host.depth,
                    host.radius_px,
                    host_gap,
                    stage.unit,
                    slot,
                    lap,
                );
                (bx, by, bs * quiet_lap_scale, bd, lap)
            }
            OrbitPose::Park => {
                let bob = (time_sec * 1.1 + phase).sin() * 1.2 * u;
                let side_mag = slot.div_ceil(2) as f32;
                let side = if slot % 2 == 1 { side_mag } else { -side_mag };
                let bx = host.x + side * 28.0 * u;
                let by = host.y - host.radius_px - (PLANET_TOP_GEAR[p_idx] * 2.6 + 21.0) * u + bob;
                (bx, by, host.scale * 0.96, host.depth + 0.06, 0.0)
            }
            OrbitPose::Stand => {
                let stand_angle = -0.55 - slot as f32 * 0.75;
                let (sin_s, cos_s) = stand_angle.sin_cos();
                let bx = host.x + sin_s * (host.radius_px + 11.0 * u);
                let by = host.y - cos_s * (host.radius_px + 12.0 * u);
                (bx, by, host.scale, host.depth - 0.01, 0.0)
            }
        };

        let slot_at = BotPlace {
            x,
            y,
            scale: b_scale,
            depth: b_depth,
        };
        let Some(at) = apply_effect(b.effect, slot_at, &stage, time_sec, &mut sparks) else {
            continue;
        };
        let BotPlace {
            x,
            y,
            scale: b_scale,
            depth: b_depth,
        } = at;

        let pixel = (BOT_PIXEL * stage.unit * b_scale).max(1.0);
        let hit_size = (16.0 * pixel).max(32.0);
        bots.push(OrbitBotGeom {
            input_idx,
            bot_idx: b.bot_idx,
            palette_idx: b.palette_idx,
            planet_idx: p_idx,
            pose: b.pose,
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
            host_gap,
            host_dim: host.dim,
            hovered: b.hovered,
            selected: b.selected,
            phase,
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

fn apply_effect(
    effect: OrbitBotEffect,
    slot: BotPlace,
    stage: &OrbitStageGeom,
    time_sec: f32,
    sparks: &mut Vec<OrbitSpark>,
) -> Option<BotPlace> {
    let unit = stage.unit;
    match effect {
        OrbitBotEffect::None => Some(slot),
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
                weld(sparks, bench.x, bench.y + 8.0 * unit, unit, time_sec);
                return Some(BotPlace {
                    scale: ((built * 6.0).ceil() / 6.0).max(0.2),
                    ..bench
                });
            }
            let flown = (t - FORGE_SHARE) / (1.0 - FORGE_SHARE);
            burst(sparks, bench.x, bench.y, unit, flown * 2.0, BUILT);
            Some(flight(bench, slot, flown, unit))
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
                return Some(flight(slot, roger, t / FLY_HOME_SHARE, unit));
            }
            let age = (t - FLY_HOME_SHARE) / (1.0 - FLY_HOME_SHARE);
            burst(sparks, roger.x, roger.y, unit, age, HOME);
            None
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
    let lift = (PI * k).sin() * ((to.x - from.x).hypot(to.y - from.y) * 0.28).min(90.0 * unit);
    BotPlace {
        x: mix(from.x, to.x),
        y: mix(from.y, to.y) - lift,
        scale: mix(from.scale, to.scale),
        depth: mix(from.depth, to.depth),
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
            bots: (0..4)
                .map(|i| OrbitBotInput {
                    bot_idx: i,
                    palette_idx: i,
                    planet_idx: 0,
                    pose: OrbitPose::Orbit,
                    sign: None,
                    hovered: false,
                    selected: false,
                    effect: OrbitBotEffect::None,
                })
                .collect(),
            is_still: true,
            ..OrbitSceneParams::default()
        };
        let places = |time| {
            let scene = compute_orbit_scene(bounds, time, &params);
            let planet = scene.planets[0].y;
            assert!(scene.bots.iter().all(|bot| bot.y > planet - 20.0));
            assert!(scene.bots.iter().all(|bot| bot.lap_angle.sin() > 0.0));
            scene
                .bots
                .iter()
                .map(|bot| (bot.x, bot.y))
                .collect::<Vec<_>>()
        };
        assert_eq!(places(0.0), places(7.3));
    }

    #[test]
    fn a_new_robot_is_built_above_roger_and_a_merged_one_flies_home() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let scene = |effect| {
            let params = OrbitSceneParams {
                bots: vec![OrbitBotInput {
                    bot_idx: 0,
                    palette_idx: 0,
                    planet_idx: 0,
                    pose: OrbitPose::Orbit,
                    sign: None,
                    hovered: false,
                    selected: false,
                    effect,
                }],
                ..OrbitSceneParams::default()
            };
            compute_orbit_scene(bounds, 1.0, &params)
        };
        let settled = scene(OrbitBotEffect::None);
        assert!(settled.sparks.is_empty());

        let building = scene(OrbitBotEffect::Arriving(100));
        assert_eq!(building.bots[0].x, building.stage.center_x);
        assert!(building.bots[0].y < building.stage.center_y);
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
    fn single_planet_mode_routes_all_bots_to_planet_zero() {
        let bounds = Rect::new(0.0, 0.0, 1268.0, 770.0);
        let params = OrbitSceneParams {
            bots: (0..3)
                .map(|i| OrbitBotInput {
                    bot_idx: i,
                    palette_idx: i,
                    planet_idx: usize::from(i),
                    pose: OrbitPose::Orbit,
                    sign: None,
                    hovered: false,
                    selected: false,
                    effect: OrbitBotEffect::None,
                })
                .collect(),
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
}
