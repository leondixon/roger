use crate::main_view::RenderCtx;
use roger_core::orbit::{
    OrbitBotEffect, ARRIVAL_MS, DEPARTURE_MS, FLIGHT_MS, NOD_MS, QUIET_REST,
};
use roger_core::{
    Ease, OrbitBotInput, OrbitMood, OrbitPlanetInput, OrbitPose, OrbitSceneParams, ThreadsDockView,
};
use roger_layout::Element;
use roger_state::{DeckCard, DeckCardKind};

pub(super) struct OrbitBotMeta {
    pub(super) task_id: String,
    pub(super) title: String,
    pub(super) bot_name: &'static str,
    pub(super) status_label: String,
}

pub(super) struct OrbitPlanetMeta {
    pub(super) name: String,
    pub(super) thread_count: usize,
}

pub(super) struct OrbitMotionEntry {
    pub(super) key: String,
    pub(super) from: f32,
    pub(super) target: f32,
    pub(super) ms: u32,
    pub(super) ease: Ease,
}

pub(super) struct OrbitSceneData {
    pub(super) params: OrbitSceneParams,
    pub(super) planets: Vec<OrbitPlanetMeta>,
    pub(super) bots: Vec<OrbitBotMeta>,
    pub(super) motions: Vec<OrbitMotionEntry>,
}

pub(super) fn reply_card(cards: &[DeckCard]) -> Option<usize> {
    cards
        .iter()
        .position(|card| card.kind == DeckCardKind::Reply)
}

fn effect_key(seq: u32) -> String {
    format!("orbit-fx-{seq}")
}

fn orbit_progress(ctx: &RenderCtx<'_>, seq: u32) -> u16 {
    (ctx.ui.motion.value(&effect_key(seq), 0.0) * 1000.0) as u16
}

pub(super) fn with_orbit_motions(
    ctx: &RenderCtx<'_>,
    mut canvas: Element,
    motions: &[OrbitMotionEntry],
) -> Element {
    let events = &ctx.state.features.canvas.orbit_events;
    let timed = events
        .arrived
        .iter()
        .map(|event| (event.seq, ARRIVAL_MS))
        .chain(events.merged.iter().map(|event| (event.seq, DEPARTURE_MS)))
        .chain(events.moved.iter().map(|event| (event.seq, FLIGHT_MS)))
        .chain(events.nod.map(|seq| (seq, NOD_MS)));
    for (seq, ms) in timed {
        canvas = canvas.with_motion(effect_key(seq), 0.0, 1.0, ms, Ease::Linear);
    }
    for m in motions {
        canvas = canvas.with_motion(m.key.clone(), m.from, m.target, m.ms, m.ease);
    }
    canvas
}

fn hovered_strip_task<'a>(ctx: &'a RenderCtx<'_>, cards: &'a [DeckCard]) -> Option<&'a str> {
    let idx = ctx
        .hovered_test_id?
        .strip_prefix("orbit-card-")?
        .parse::<usize>()
        .ok()?;
    let card = cards.get(idx)?;
    ctx.state
        .card_thread(card)
        .map(|t| t.id.as_str())
        .or_else(|| (!card.task_id.is_empty()).then_some(card.task_id.as_str()))
}

pub(super) fn build_orbit_scene_data(
    ctx: &RenderCtx<'_>,
    is_card_open: bool,
    is_quiet_light: bool,
) -> OrbitSceneData {
    let cards = ctx.deck_cards();
    let world = ctx.state.orbit_world();
    let events = &ctx.state.features.canvas.orbit_events;
    let is_still = ctx.ui.motion.reduced;

    let hovered_planet = if is_card_open {
        None
    } else {
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-planet-"))
            .and_then(|s| s.parse::<usize>().ok())
    };
    let strip_hover = if is_card_open {
        None
    } else {
        hovered_strip_task(ctx, cards)
    };
    let hovered_bot_task = if is_card_open {
        None
    } else {
        let tabbed_to = ctx.ui.focus.focused_test_id.as_deref();
        let tabbed_to = tabbed_to.filter(|_| ctx.ui.shows_ring());
        ctx.hovered_test_id
            .and_then(|tid| tid.strip_prefix("orbit-bot-"))
            .or(strip_hover)
            .or_else(|| ctx.ui.hovered_dock_task())
            .or_else(|| tabbed_to.and_then(|tid| tid.strip_prefix("task-row-")))
    };
    let focused_planet = if is_card_open {
        None
    } else {
        ctx.state
            .orbit_focused_planet
            .filter(|&fp| fp < world.planets.len())
    };

    let mut motions = Vec::with_capacity(world.planets.len() * 4 + world.bots.len() * 3);

    let mut planet_needs_you = vec![false; world.planets.len()];
    let mut planet_working = vec![0usize; world.planets.len()];
    let mut hovered_bot_planet: Option<usize> = None;
    for b in &world.bots {
        if let Some(p_idx) = b.planet_idx {
            if b.sign.is_some() {
                planet_needs_you[p_idx] = true;
            }
            if b.pose == OrbitPose::Orbit {
                planet_working[p_idx] += 1;
            }
            if hovered_bot_task == Some(b.task_id.as_str()) {
                hovered_bot_planet = Some(p_idx);
            }
        }
    }

    let mut planet_inputs = Vec::with_capacity(world.planets.len());
    let mut planet_meta = Vec::with_capacity(world.planets.len());
    for (i, p) in world.planets.iter().enumerate() {
        let is_focused = focused_planet == Some(i);
        let is_hot = is_focused || hovered_planet == Some(i) || hovered_bot_planet == Some(i);
        let target_focus = if is_focused { 1.0 } else { 0.0 };
        let target_hot = if is_hot { 1.0 } else { 0.0 };
        let target_dim = if let Some(fp) = focused_planet {
            if fp == i { 0.0 } else { 1.0 }
        } else if is_quiet_light && !is_hot && !planet_needs_you[i] {
            QUIET_REST
        } else {
            0.0
        };
        let target_activity = (planet_working[i] as f32 * 0.5).min(1.0);

        let fk = format!("orbit-pf-{}", p.id);
        let hk = format!("orbit-ph-{}", p.id);
        let dk = format!("orbit-pd-{}", p.id);
        let ak = format!("orbit-pa-{}", p.id);
        let focus_t = ctx.ui.motion.value(&fk, target_focus);
        let hot_t = ctx.ui.motion.value(&hk, target_hot);
        let dim_t = ctx.ui.motion.value(&dk, target_dim);
        let activity_t = ctx.ui.motion.value(&ak, target_activity);
        motions.push(OrbitMotionEntry {
            key: fk,
            from: target_focus,
            target: target_focus,
            ms: 500,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: hk,
            from: target_hot,
            target: target_hot,
            ms: 240,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: dk,
            from: target_dim,
            target: target_dim,
            ms: 500,
            ease: Ease::Out,
        });
        motions.push(OrbitMotionEntry {
            key: ak,
            from: target_activity,
            target: target_activity,
            ms: 500,
            ease: Ease::Out,
        });

        planet_inputs.push(OrbitPlanetInput {
            style: p.style,
            ring: p.ring,
            base_angle: p.angle,
            base_scale: p.scale,
            focus_t,
            hot_t,
            dim_t,
            activity_t,
        });
        planet_meta.push(OrbitPlanetMeta {
            name: p.name.clone(),
            thread_count: p.thread_count,
        });
    }

    let planet_index_by_id: std::collections::HashMap<&str, usize> = world
        .planets
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();

    let host_buckets = world.planets.len() + 1;
    let mut orbit_totals = vec![0usize; host_buckets];
    for b in &world.bots {
        if b.pose == OrbitPose::Orbit {
            let bucket = b.planet_idx.unwrap_or(world.planets.len());
            orbit_totals[bucket] += 1;
        }
    }
    let mut orbit_seen = vec![0usize; host_buckets];
    let mut pose_slots = vec![[0usize; 3]; host_buckets];

    let active_deck_task_id = if is_card_open && !cards.is_empty() {
        let idx = ctx.state.selected_deck_index.min(cards.len() - 1);
        let card = &cards[idx];
        ctx.state
            .card_thread(card)
            .map(|t| t.id.as_str())
            .or_else(|| (!card.task_id.is_empty()).then_some(card.task_id.as_str()))
    } else {
        None
    };

    let mut bots = Vec::with_capacity(world.bots.len() + events.merged.len());
    let mut bot_meta = Vec::with_capacity(world.bots.len() + events.merged.len());

    for b in &world.bots {
        let bucket = b.planet_idx.unwrap_or(world.planets.len());
        let pose_i = match b.pose {
            OrbitPose::Orbit => 0,
            OrbitPose::Park => 1,
            OrbitPose::Stand => 2,
        };
        let raw_slot = pose_slots[bucket][pose_i];
        pose_slots[bucket][pose_i] += 1;

        let lap_offset = if b.pose == OrbitPose::Orbit {
            let crew_i = orbit_seen[bucket];
            orbit_seen[bucket] += 1;
            let total_crew = orbit_totals[bucket].max(1);
            let target_lap = if is_still {
                (crew_i as f32 + 0.5) / (total_crew as f32 + 0.5) * std::f32::consts::PI
            } else {
                (crew_i as f32 / total_crew as f32) * std::f32::consts::TAU
            };
            let lk = format!("orbit-lap-{}", b.task_id);
            let cur = ctx.ui.motion.value(&lk, target_lap);
            motions.push(OrbitMotionEntry {
                key: lk,
                from: target_lap,
                target: target_lap,
                ms: 1200,
                ease: Ease::Out,
            });
            Some(cur)
        } else {
            None
        };

        let slot_override = if b.pose != OrbitPose::Orbit {
            let sk = format!("orbit-slot-{}", b.task_id);
            let target_slot = raw_slot as f32;
            let cur = ctx.ui.motion.value(&sk, target_slot);
            motions.push(OrbitMotionEntry {
                key: sk,
                from: target_slot,
                target: target_slot,
                ms: 450,
                ease: Ease::Out,
            });
            Some(cur)
        } else {
            Some(raw_slot as f32)
        };

        let arriving = events.arrived.iter().find(|e| e.task_id == b.task_id);
        let moving = events.moved.iter().find(|e| e.task_id == b.task_id);
        let effect = if let Some(ev) = arriving.filter(|_| b.pose == OrbitPose::Orbit) {
            let p = orbit_progress(ctx, ev.seq);
            if p < 1000 && !is_still {
                OrbitBotEffect::Arriving(p)
            } else {
                OrbitBotEffect::None
            }
        } else if let Some(mv) = moving {
            let p = orbit_progress(ctx, mv.seq);
            if p < 1000 && !is_still {
                let from_planet = mv
                    .from_planet_id
                    .as_deref()
                    .and_then(|id| planet_index_by_id.get(id).copied());
                OrbitBotEffect::Flying {
                    from_planet,
                    from_pose: mv.from_pose,
                    from_slot: mv.from_slot,
                    from_lap: mv.from_lap,
                    permille: p,
                }
            } else {
                OrbitBotEffect::None
            }
        } else {
            OrbitBotEffect::None
        };

        let hovered = hovered_bot_task == Some(b.task_id.as_str());
        let selected = is_card_open && active_deck_task_id == Some(b.task_id.as_str());
        let target_hot = if hovered || selected { 1.0 } else { 0.0 };
        let bhk = format!("orbit-bh-{}", b.task_id);
        let hot_t = ctx.ui.motion.value(&bhk, target_hot);
        motions.push(OrbitMotionEntry {
            key: bhk,
            from: target_hot,
            target: target_hot,
            ms: 200,
            ease: Ease::Out,
        });

        let settled = matches!(effect, OrbitBotEffect::None);
        let tucked = is_quiet_light
            && b.mood != OrbitMood::Awake
            && settled
            && !hovered
            && !selected
            && (focused_planet.is_none() || b.planet_idx != focused_planet);

        bots.push(OrbitBotInput {
            task_id: b.task_id.clone(),
            bot_idx: b.bot_idx,
            palette_idx: b.palette_idx,
            planet_idx: b.planet_idx.unwrap_or(0),
            host_is_roger: b.planet_idx.is_none(),
            pose: b.pose,
            mood: b.mood,
            sign: b.sign,
            hovered,
            selected,
            hot_t,
            lap_offset,
            slot_override,
            phase: Some(b.phase),
            tucked,
            effect,
        });
        bot_meta.push(OrbitBotMeta {
            task_id: b.task_id.clone(),
            title: b.title.clone(),
            bot_name: b.bot_name,
            status_label: b.status_label.clone(),
        });
    }

    for event in &events.merged {
        let progress = orbit_progress(ctx, event.seq);
        if progress >= 1000 || is_still {
            continue;
        }
        let Some(task) = ctx
            .state
            .history_tasks
            .iter()
            .find(|t| t.id == event.task_id)
        else {
            continue;
        };
        let p_idx = task
            .project_id
            .as_deref()
            .and_then(|id| planet_index_by_id.get(id).copied());
        let id = roger_state::logic::threads::crew::resolve_crew_identities(
            &[task.id.as_str()],
            &std::collections::HashMap::new(),
        )[&task.id];
        bots.push(OrbitBotInput {
            task_id: task.id.clone(),
            bot_idx: id.bot as u8,
            palette_idx: id.palette as u8,
            planet_idx: p_idx.unwrap_or(0),
            host_is_roger: p_idx.is_none(),
            pose: event.pose,
            mood: OrbitMood::Awake,
            sign: None,
            hovered: false,
            selected: false,
            hot_t: 0.0,
            lap_offset: Some(event.lap_offset),
            slot_override: Some(event.slot as f32),
            phase: None,
            tucked: false,
            effect: OrbitBotEffect::Leaving(progress),
        });
        bot_meta.push(OrbitBotMeta {
            task_id: task.id.clone(),
            title: task.title.clone(),
            bot_name: id.bot.name(),
            status_label: "Completed".to_string(),
        });
    }

    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    let narrow_overlay = stage_w < 940.0;
    let dock_open = crate::features::dock::is_expanded(ctx);
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let right_dock_w: f32 = if dock_open && !narrow_overlay {
        if elevated_dock || crate::features::slack::is_open(ctx) {
            308.0
        } else {
            264.0
        }
    } else {
        0.0
    };
    let linear_w: f32 = if crate::features::linear::pane_shown(ctx) && !narrow_overlay {
        264.0
    } else {
        0.0
    };
    let max_side = right_dock_w.max(linear_w);
    let side_inset = if max_side > 0.0 { max_side + 32.0 } else { 0.0 };
    let lifted_chrome = stage_w < 1104.0;

    let params = OrbitSceneParams {
        side_inset,
        lifted_chrome,
        focused_planet,
        hovered_planet,
        planets: Some(planet_inputs),
        bots,
        is_card_open,
        is_quiet_light,
        planet_count: world.planets.len(),
        is_still,
        turn: ctx.state.features.canvas.orbit_turn,
        parallax: ctx.state.features.canvas.orbit_parallax,
        has_reply: reply_card(cards).is_some(),
        forging: ctx.state.is_roger_replying(),
        nod: events.nod.map_or(0, |seq| orbit_progress(ctx, seq)),
        beat_tick: if ctx.state.now_ms > 0 {
            ((ctx.state.now_ms / i64::from(roger_core::ROBOT_TICK_MS)) as u32).max(1)
        } else {
            0
        },
        flare: 0.0,
    };
    OrbitSceneData {
        params,
        planets: planet_meta,
        bots: bot_meta,
        motions,
    }
}
