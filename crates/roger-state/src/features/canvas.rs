use crate::events::TaskHome;
use crate::logic::threads::subthreads::{group_subthreads, short_subthread_names};
use crate::logic::threads::thread_status::describe_thread_status;
use crate::logic::threads::threads_hud::{select_threads_hud_state, ThreadsHudOptions};
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind};
use roger_core::{
    CanvasAction, CanvasMode, DragEvent, DragPhase, OrbitMood, OrbitPose, OrbitSign, ViewMode,
    CROWDED_PLANETS, FIRST_ANGLE, INNER_RING, ORBIT_FILL_PLANETS, PLANET_NAMES,
};
use roger_protocol::{OrchTask, OrchTaskStatus, RepoActivityResponse, TaskCommand};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasState {
    pub repo_activity: Option<RepoActivityResponse>,
    #[serde(skip)]
    pub orbit_events: OrbitEvents,
    #[serde(skip)]
    pub orbit_turn: f32,
    #[serde(skip)]
    pub orbit_parallax: [f32; 2],
    #[serde(skip)]
    orbit_drag: Option<(i32, f32)>,
    #[serde(skip)]
    pub(crate) window_height: f32,
    #[serde(skip)]
    orbit_populated: bool,
    #[serde(skip)]
    last_bot_places: HashMap<String, OrbitBotPlace>,
}

#[derive(Debug, Clone, PartialEq)]
struct OrbitBotPlace {
    planet_id: Option<String>,
    pose: OrbitPose,
    slot: usize,
    lap_offset: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrbitEvent {
    pub task_id: String,
    pub seq: u32,
    pub slot: usize,
    pub pose: OrbitPose,
    pub lap_offset: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrbitMoveEvent {
    pub task_id: String,
    pub seq: u32,
    pub from_planet_id: Option<String>,
    pub from_pose: OrbitPose,
    pub from_slot: f32,
    pub from_lap: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrbitEvents {
    pub arrived: Vec<OrbitEvent>,
    pub merged: Vec<OrbitEvent>,
    pub moved: Vec<OrbitMoveEvent>,
    pub nod: Option<u32>,
    last_seq: u32,
}

impl OrbitEvents {
    fn next_seq(&mut self) -> u32 {
        self.last_seq += 1;
        self.last_seq
    }

    fn event(&mut self, task_id: &str, slot: usize, pose: OrbitPose, lap_offset: f32) -> OrbitEvent {
        let seq = self.next_seq();
        OrbitEvent {
            task_id: task_id.to_string(),
            seq,
            slot,
            pose,
            lap_offset,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrbitWorldPlanet {
    pub id: String,
    pub name: String,
    pub style: usize,
    pub ring: f32,
    pub angle: f32,
    pub scale: f32,
    pub thread_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrbitWorldBot {
    pub task_id: String,
    pub title: String,
    pub status_label: String,
    pub planet_id: Option<String>,
    pub planet_idx: Option<usize>,
    pub pose: OrbitPose,
    pub mood: OrbitMood,
    pub sign: Option<OrbitSign>,
    pub bot_idx: u8,
    pub palette_idx: u8,
    pub bot_name: &'static str,
    pub phase: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrbitWorld {
    pub planets: Vec<OrbitWorldPlanet>,
    pub bots: Vec<OrbitWorldBot>,
}

pub const ORBIT_DRAG: &str = "orbit-";
const TURN_PER_PX: f32 = 0.004;
const TITLEBAR_HEIGHT: f32 = 44.0;
const STAGE_BOTTOM_MARGIN: f32 = 6.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 820.0;

fn deck_card_sign(card: &DeckCard) -> Option<OrbitSign> {
    match card.kind {
        DeckCardKind::Plan => Some(OrbitSign::Plan),
        DeckCardKind::Decision => Some(OrbitSign::Decision),
        DeckCardKind::Permission | DeckCardKind::Approval => Some(OrbitSign::Permission),
        DeckCardKind::Review | DeckCardKind::Audit | DeckCardKind::Results => {
            Some(OrbitSign::Review)
        }
        DeckCardKind::Blocked
        | DeckCardKind::Failed
        | DeckCardKind::Chat
        | DeckCardKind::Reply
        | DeckCardKind::McpSetup => None,
    }
}

fn task_phase(task_id: &str) -> f32 {
    let hash = task_id
        .bytes()
        .fold(2_166_136_261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
    (hash as f32 / u32::MAX as f32) * TAU
}

fn sorted_repos(state: &AppState) -> Vec<(String, String)> {
    if !state.projects.is_empty() {
        let mut projects: Vec<_> = state.projects.iter().collect();
        projects.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        return projects
            .into_iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
    }
    if state.connection.is_demo() {
        return PLANET_NAMES
            .iter()
            .enumerate()
            .map(|(i, name)| (format!("demo-planet-{i}"), (*name).to_string()))
            .collect();
    }
    Vec::new()
}

fn select_repos(repos: &[(String, String)], busy: &HashSet<&str>) -> Vec<(String, String)> {
    let mut quiet_slots = ORBIT_FILL_PLANETS.saturating_sub(busy.len());
    repos
        .iter()
        .filter(|(id, _)| {
            if busy.contains(id.as_str()) {
                true
            } else if quiet_slots > 0 {
                quiet_slots -= 1;
                true
            } else {
                false
            }
        })
        .cloned()
        .collect()
}

fn bot_places_of(world: &OrbitWorld) -> HashMap<String, OrbitBotPlace> {
    let mut orbit_totals: HashMap<Option<String>, usize> = HashMap::new();
    for bot in &world.bots {
        if bot.pose == OrbitPose::Orbit {
            *orbit_totals.entry(bot.planet_id.clone()).or_default() += 1;
        }
    }
    let mut orbit_seen: HashMap<Option<String>, usize> = HashMap::new();
    let mut slot_counts: HashMap<(Option<String>, OrbitPose), usize> = HashMap::new();
    let mut places = HashMap::with_capacity(world.bots.len());
    for bot in &world.bots {
        let slot = *slot_counts
            .entry((bot.planet_id.clone(), bot.pose))
            .and_modify(|c| *c += 1)
            .or_insert(1)
            - 1;
        let lap_offset = if bot.pose == OrbitPose::Orbit {
            let idx = *orbit_seen
                .entry(bot.planet_id.clone())
                .and_modify(|c| *c += 1)
                .or_insert(1)
                - 1;
            let total = orbit_totals
                .get(&bot.planet_id)
                .copied()
                .unwrap_or(1)
                .max(1);
            (idx as f32 / total as f32) * TAU
        } else {
            0.0
        };
        places.insert(
            bot.task_id.clone(),
            OrbitBotPlace {
                planet_id: bot.planet_id.clone(),
                pose: bot.pose,
                slot,
                lap_offset,
            },
        );
    }
    places
}

impl AppState {
    fn orbit_shown(&self) -> bool {
        self.view_mode == ViewMode::Main
            && self.canvas_mode == CanvasMode::Orbit25
            && !self.prefs.plain_view
    }

    pub fn canvas_tracks_thread(&self, task_id: &str) -> bool {
        if self.prefs.plain_view {
            return false;
        }
        if self.canvas_mode == CanvasMode::Orbit25 {
            let world = self.orbit_world();
            return world.bots.iter().any(|bot| bot.task_id == task_id);
        }
        self.deck_cards().is_empty()
            && self.task_by_id(task_id).is_some_and(|task| {
                matches!(
                    task.status,
                    OrchTaskStatus::Running
                        | OrchTaskStatus::NeedsDecision
                        | OrchTaskStatus::NeedsApproval
                )
            })
    }

    pub fn orbit_world(&self) -> OrbitWorld {
        let repos = sorted_repos(self);
        let cards = self.deck_cards();
        let mut signs: HashMap<&str, OrbitSign> = HashMap::new();
        let mut card_keys: HashMap<String, String> = HashMap::new();
        for card in &cards {
            if !matches!(card.kind, DeckCardKind::Blocked | DeckCardKind::Failed) {
                for id in card.task_ids() {
                    card_keys
                        .entry(id.to_string())
                        .or_insert_with(|| card.id.clone());
                }
            }
            if let Some(sign) = deck_card_sign(card) {
                for id in card.task_ids() {
                    signs.entry(id).or_insert(sign);
                }
            }
        }

        let all_tasks: Vec<&OrchTask> = self.every_task().collect();
        let task_by_id: HashMap<&str, &OrchTask> = all_tasks
            .iter()
            .map(|task| (task.id.as_str(), *task))
            .collect();

        let sub_groups = group_subthreads(all_tasks.iter().copied());
        let mut canvas_titles: HashMap<&str, String> = HashMap::new();
        for (parent_id, subs) in &sub_groups.by_parent {
            if let Some(parent) = task_by_id.get(parent_id) {
                for (sub, short) in subs.iter().zip(short_subthread_names(subs)) {
                    canvas_titles.insert(sub.id.as_str(), format!("{}: {}", parent.title, short));
                }
            }
        }

        let orbit_tasks: Vec<&OrchTask> = all_tasks
            .iter()
            .copied()
            .filter(|task| {
                let has_parent = task
                    .parent_task_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .is_some_and(|id| task_by_id.contains_key(id));
                !has_parent || task.status.is_live() || card_keys.contains_key(&task.id)
            })
            .collect();

        let hud = select_threads_hud_state(
            orbit_tasks,
            &ThreadsHudOptions {
                card_keys: Some(&card_keys),
                ..ThreadsHudOptions::at(self.now_ms)
            },
        );
        let groups = hud.visible;

        let known_repo_ids: HashSet<&str> = repos.iter().map(|(id, _)| id.as_str()).collect();
        let demo_mode = self.projects.is_empty() && self.connection.is_demo();
        let planet_id_of = |task: &OrchTask| -> Option<String> {
            if demo_mode {
                let idx = self.project_index_for_task(task).min(repos.len().saturating_sub(1));
                return repos.get(idx).map(|(id, _)| id.clone());
            }
            let pid = task.project_id.as_deref()?;
            if known_repo_ids.contains(pid) {
                Some(pid.to_string())
            } else {
                repos
                    .iter()
                    .find(|(_, name)| name.eq_ignore_ascii_case(pid))
                    .map(|(id, _)| id.clone())
            }
        };

        let mut raw_bots: Vec<(&OrchTask, OrbitPose, OrbitMood, Option<OrbitSign>)> = Vec::new();
        for task in &groups.attention {
            let sign = signs.get(task.id.as_str()).copied().unwrap_or(
                if task.status == OrchTaskStatus::ReadyToShip {
                    OrbitSign::Review
                } else {
                    OrbitSign::Decision
                },
            );
            let pose = if sign == OrbitSign::Review {
                OrbitPose::Stand
            } else {
                OrbitPose::Park
            };
            raw_bots.push((task, pose, OrbitMood::Awake, Some(sign)));
        }
        for task in &groups.working {
            raw_bots.push((task, OrbitPose::Orbit, OrbitMood::Awake, None));
        }
        for task in &groups.blocked {
            raw_bots.push((task, OrbitPose::Stand, OrbitMood::Asleep, None));
        }
        for task in &groups.paused {
            raw_bots.push((task, OrbitPose::Stand, OrbitMood::Asleep, None));
        }
        for task in groups
            .ended
            .iter()
            .filter(|task| task.status == OrchTaskStatus::Failed)
        {
            raw_bots.push((task, OrbitPose::Stand, OrbitMood::Failed, None));
        }

        let mut count_by_repo: HashMap<String, usize> = HashMap::new();
        let mut bot_planet_ids: Vec<Option<String>> = Vec::with_capacity(raw_bots.len());
        for (task, _, _, _) in &raw_bots {
            let pid = planet_id_of(task);
            if let Some(id) = &pid {
                *count_by_repo.entry(id.clone()).or_default() += 1;
            }
            bot_planet_ids.push(pid);
        }

        let busy_ids: HashSet<&str> = count_by_repo.keys().map(String::as_str).collect();
        let shown = select_repos(&repos, &busy_ids);
        let total = shown.len();
        let step_mult = if total % 2 == 1 && total > 3 { 2.0 } else { 1.0 };
        let step = (step_mult * TAU) / total.max(1) as f32;
        let planets: Vec<OrbitWorldPlanet> = shown
            .iter()
            .enumerate()
            .map(|(i, (id, name))| {
                let style = repos.iter().position(|(rid, _)| rid == id).unwrap_or(i);
                let ring = if total == 1 {
                    0.75
                } else {
                    INNER_RING + (1.0 - INNER_RING) * (i as f32) / ((total - 1) as f32)
                };
                OrbitWorldPlanet {
                    id: id.clone(),
                    name: name.clone(),
                    style,
                    ring,
                    angle: FIRST_ANGLE + (i as f32) * step,
                    scale: (CROWDED_PLANETS / total.max(1) as f32).min(1.0),
                    thread_count: count_by_repo.get(id).copied().unwrap_or(0),
                }
            })
            .collect();

        let planet_index_by_id: HashMap<&str, usize> = planets
            .iter()
            .enumerate()
            .map(|(idx, p)| (p.id.as_str(), idx))
            .collect();

        let bot_ids: Vec<&str> = raw_bots.iter().map(|(t, _, _, _)| t.id.as_str()).collect();
        let identities = self.orbit_crew_identities(&self.dock_threads(), &bot_ids);

        let bots: Vec<OrbitWorldBot> = raw_bots
            .into_iter()
            .zip(bot_planet_ids)
            .map(|((task, pose, mood, sign), planet_id)| {
                let planet_idx = planet_id
                    .as_deref()
                    .and_then(|id| planet_index_by_id.get(id).copied());
                let identity = identities[&task.id];
                let title = canvas_titles
                    .get(task.id.as_str())
                    .cloned()
                    .unwrap_or_else(|| task.title.clone());
                let status_label = describe_thread_status(task).label.to_string();
                OrbitWorldBot {
                    task_id: task.id.clone(),
                    title,
                    status_label,
                    planet_id,
                    planet_idx,
                    pose,
                    mood,
                    sign,
                    bot_idx: identity.bot as u8,
                    palette_idx: identity.palette as u8,
                    bot_name: identity.bot.name(),
                    phase: task_phase(&task.id),
                }
            })
            .collect();

        OrbitWorld { planets, bots }
    }

    pub fn sync_orbit_state(&mut self) {
        let world = self.orbit_world();
        let next_places = bot_places_of(&world);
        if self.orbit_shown() && self.features.canvas.orbit_populated {
            let mut new_moves = Vec::new();
            for bot in &world.bots {
                if let Some(prev) = self.features.canvas.last_bot_places.get(&bot.task_id) {
                    if prev.planet_id != bot.planet_id || prev.pose != bot.pose {
                        let seq = self.features.canvas.orbit_events.next_seq();
                        new_moves.push(OrbitMoveEvent {
                            task_id: bot.task_id.clone(),
                            seq,
                            from_planet_id: prev.planet_id.clone(),
                            from_pose: prev.pose,
                            from_slot: prev.slot as f32,
                            from_lap: prev.lap_offset,
                        });
                    }
                }
            }
            let events = &mut self.features.canvas.orbit_events;
            events
                .moved
                .retain(|m| next_places.contains_key(&m.task_id));
            for m in new_moves {
                events.moved.retain(|old| old.task_id != m.task_id);
                events.moved.push(m);
            }
        }
        self.features.canvas.last_bot_places = next_places;
        self.features.canvas.orbit_populated = self.orbit_shown();
    }

    pub(crate) fn note_orbit_change(&mut self, task: &OrchTask, home: TaskHome) {
        if !self.orbit_shown() {
            return;
        }
        let slot = self.tasks.iter().position(|known| known.id == task.id);
        let prev = self.features.canvas.last_bot_places.get(&task.id).cloned();
        let events = &mut self.features.canvas.orbit_events;
        match slot {
            None if home == TaskHome::Active => {
                events.merged.retain(|event| event.task_id != task.id);
                let event = events.event(&task.id, self.tasks.len(), OrbitPose::Orbit, 0.0);
                events.arrived.push(event);
            }
            Some(slot) if home == TaskHome::Finished => {
                let (from_slot, from_pose, from_lap) = prev.map_or(
                    (slot, OrbitPose::Orbit, 0.0),
                    |p| (p.slot, p.pose, p.lap_offset),
                );
                let event = events.event(&task.id, from_slot, from_pose, from_lap);
                events.merged.push(event);
            }
            _ => {}
        }
    }

    pub(crate) fn nod_roger(&mut self) {
        let events = &mut self.features.canvas.orbit_events;
        events.nod = Some(events.next_seq());
    }

    /// why: an orbit that comes back into view must not replay what happened out of sight.
    pub(crate) fn forget_unseen_orbit_events(&mut self) {
        if !self.orbit_shown() {
            let events = &mut self.features.canvas.orbit_events;
            events.arrived.clear();
            events.merged.clear();
            events.moved.clear();
            events.nod = None;
            self.features.canvas.orbit_populated = false;
        }
    }

    pub(crate) fn turn_orbit(&mut self, event: &DragEvent) {
        let canvas = &mut self.features.canvas;
        if event.phase == DragPhase::Start {
            let height = match canvas.window_height {
                height if height > 0.0 => height,
                _ => DEFAULT_WINDOW_HEIGHT,
            };
            let pressed_at = (event.y - event.dy) as f32;
            // why: the far side of a turntable moves the opposite way to the near side.
            let far = pressed_at < (TITLEBAR_HEIGHT + height - STAGE_BOTTOM_MARGIN) * 0.5;
            canvas.orbit_drag = Some((event.x - event.dx, if far { 1.0 } else { -1.0 }));
        }
        let Some((last, direction)) = canvas.orbit_drag else {
            return;
        };
        if event.phase == DragPhase::Cancel {
            canvas.orbit_drag = None;
            return;
        }
        canvas.orbit_turn += (event.x - last) as f32 * TURN_PER_PX * direction;
        canvas.orbit_drag = (event.phase != DragPhase::End).then_some((event.x, direction));
    }

    pub(crate) fn apply_canvas(&mut self, action: CanvasAction) -> Option<BackendEffect> {
        match action {
            CanvasAction::SetPlainView(plain) => {
                self.edit_prefs(|prefs| prefs.plain_view = plain);
                None
            }
            CanvasAction::LoadRepoActivity => self.request(TaskCommand::RepoActivity {}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{OrchDecision, OrchTaskStatus, Project};

    fn drag(phase: DragPhase, x: i32, y: i32, dx: i32) -> DragEvent {
        DragEvent {
            id: "orbit-ambient".into(),
            phase,
            x,
            y,
            dx,
            dy: 0,
        }
    }

    #[test]
    fn a_thread_is_only_tracked_while_the_canvas_shows_it() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.tasks = vec![OrchTask {
            id: "live".into(),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        }];
        state.canvas_mode = CanvasMode::Orbit25;
        assert!(state.canvas_tracks_thread("live"));
        assert!(!state.canvas_tracks_thread("gone"));

        state.canvas_mode = CanvasMode::Cards;
        assert!(state.canvas_tracks_thread("live"));
        state.tasks.push(OrchTask {
            id: "asking".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..OrchTask::default()
        });
        state.decisions = vec![OrchDecision {
            id: "question".into(),
            task_id: "asking".into(),
            kind: "decision".into(),
            status: "pending".into(),
            ..OrchDecision::default()
        }];
        assert!(!state.deck_cards().is_empty());
        assert!(!state.canvas_tracks_thread("live"));
    }

    #[test]
    fn dragging_turns_the_orbit_the_way_the_side_under_the_pointer_moves() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.turn_orbit(&drag(DragPhase::Start, 130, 600, 30));
        state.turn_orbit(&drag(DragPhase::Move, 150, 600, 50));
        state.turn_orbit(&drag(DragPhase::End, 200, 600, 100));
        assert!((state.features.canvas.orbit_turn + 0.4).abs() < 1e-5);
        state.turn_orbit(&drag(DragPhase::Move, 900, 600, 800));
        assert!((state.features.canvas.orbit_turn + 0.4).abs() < 1e-5);

        state.turn_orbit(&drag(DragPhase::Start, 200, 100, 100));
        assert!(state.features.canvas.orbit_turn.abs() < 1e-5);
    }

    #[test]
    fn only_new_and_merged_threads_seen_on_the_orbit_are_remembered() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        let mut task = OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        };
        state.receive_task(task.clone());
        state.receive_task(task.clone());
        assert_eq!(state.features.canvas.orbit_events.arrived.len(), 1);

        task.status = OrchTaskStatus::Completed;
        state.receive_task(task.clone());
        assert!(state.features.canvas.orbit_events.merged.is_empty());
        task.merged_at = Some("2026-12-26T00:00:00Z".into());
        state.receive_task(task.clone());
        assert_eq!(state.features.canvas.orbit_events.merged.len(), 1);

        state.apply_action(CanvasAction::SetPlainView(true).into());
        assert!(state.features.canvas.orbit_events.merged.is_empty());
        task.id = "otask_2".into();
        task.status = OrchTaskStatus::Running;
        state.receive_task(task);
        assert!(state.features.canvas.orbit_events.arrived.is_empty());
    }

    #[test]
    fn orbit_world_sorts_repos_by_created_at_and_records_pose_and_planet_moves() {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.projects = vec![
            Project {
                id: "p_b".into(),
                name: "allotment-map".into(),
                created_at: "2026-01-02T00:00:00Z".into(),
                ..Project::default()
            },
            Project {
                id: "p_a".into(),
                name: "returns-desk".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                ..Project::default()
            },
        ];
        let mut task = OrchTask {
            id: "otask_move".into(),
            title: "Move me".into(),
            project_id: Some("p_a".into()),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        };
        state.tasks = vec![task.clone()];
        state.sync_orbit_state();

        let world = state.orbit_world();
        assert_eq!(world.planets[0].name, "returns-desk");
        assert_eq!(world.planets[1].name, "allotment-map");
        assert_eq!(world.bots.len(), 1);
        assert_eq!(world.bots[0].pose, OrbitPose::Orbit);
        assert!(state.features.canvas.orbit_events.moved.is_empty());

        task.status = OrchTaskStatus::ReadyToShip;
        task.project_id = Some("p_b".into());
        state.receive_task(task);
        state.sync_orbit_state();
        assert_eq!(state.features.canvas.orbit_events.moved.len(), 1);
        let mv = &state.features.canvas.orbit_events.moved[0];
        assert_eq!(mv.from_planet_id.as_deref(), Some("p_a"));
        assert_eq!(mv.from_pose, OrbitPose::Orbit);
    }
}
