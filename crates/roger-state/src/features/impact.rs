use crate::logic::review::change_impact::{compute_change_impact, ChangeImpact, ImpactSource};
use crate::logic::review::domain_network::paths::resolve_task_repo;
use crate::{AppState, BackendEffect};
use roger_core::{ImpactAction, InspectorTab, UiCommand};
use roger_protocol::{GitDiffResponse, ProjectRepoIndex};
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};

pub const NODE_WIDTH: f32 = 220.0;
pub const NODE_HEIGHT: f32 = 112.0;
pub const HUB_WIDTH: f32 = 180.0;
pub const HUB_HEIGHT: f32 = 56.0;
const GAP: f32 = 24.0;
const MIN_RADIUS: f32 = 270.0;
const STRETCH: f32 = 1.35;
const SQUASH: f32 = 0.85;

pub fn node_id(domain_id: &str) -> String {
    format!("impact-domain-{domain_id}")
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpactMap {
    pub task_id: String,
    pub impact: ChangeImpact,
    pub spots: Vec<Spot>,
    pub hub: Spot,
    pub edges: Vec<(usize, usize)>,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImpactState {
    pub map: Option<ImpactMap>,
    pub selected: Option<String>,
    pub submodule: Option<String>,
    pub zoom: Option<u16>,
    key: u64,
}

impl AppState {
    pub(crate) fn apply_impact(&mut self, action: ImpactAction) -> Option<BackendEffect> {
        let impact = &mut self.features.impact;
        match action {
            ImpactAction::Select(domain) => {
                impact.selected = domain;
                impact.submodule = None;
            }
            ImpactAction::Submodule(submodule) => impact.submodule = submodule,
            ImpactAction::Zoom(zoom) => impact.zoom = zoom.map(|z| z.clamp(40, 200)),
            ImpactAction::Focus => {
                let first = impact.map.as_ref()?.impact.domains.first()?;
                let id = node_id(&first.domain_id);
                return Some(BackendEffect::Ui(UiCommand::ScrollIntoView { id }));
            }
        }
        None
    }

    pub fn impact_index(&self, task_id: &str) -> Option<&ProjectRepoIndex> {
        resolve_task_repo(self.task_by_id(task_id)?, &self.repo_indexes)
    }

    pub(crate) fn sync_impact(&mut self) {
        if self.inspector_tab != InspectorTab::Impact {
            return;
        }
        let Some(task_id) = self.inspector_task_id.clone() else {
            return;
        };
        let inputs = self
            .task_diffs
            .get(&task_id)
            .filter(|diff| diff.available && !diff.files.is_empty())
            .zip(self.impact_index(&task_id));
        let Some((diff, index)) = inputs else {
            self.features.impact.map = None;
            self.features.impact.key = 0;
            return;
        };
        let key = fingerprint(&task_id, diff, index);
        if self.features.impact.key == key && self.features.impact.map.is_some() {
            return;
        }
        let task = self.task_by_id(&task_id);
        let source = ImpactSource {
            task_id: Some(&task_id),
            title: task.map(|task| task.title.as_str()),
            branch: task.and_then(|task| task.branch.as_deref()),
        };
        let impact = compute_change_impact(index, diff, source);
        let map = lay_out(task_id.clone(), impact, index);
        let state = &mut self.features.impact;
        if state.map.as_ref().is_none_or(|old| old.task_id != task_id) {
            state.selected = None;
            state.submodule = None;
            state.zoom = None;
        }
        state.map = Some(map);
        state.key = key;
    }
}

fn fingerprint(task_id: &str, diff: &GitDiffResponse, index: &ProjectRepoIndex) -> u64 {
    let mut hasher = DefaultHasher::new();
    (task_id, &index.project_id, &index.structural_hash).hash(&mut hasher);
    (&index.indexed_at, index.domains.len(), &diff.branch).hash(&mut hasher);
    for file in &diff.files {
        (&file.path, &file.status, file.additions, file.deletions).hash(&mut hasher);
    }
    hasher.finish()
}

fn lay_out(task_id: String, impact: ChangeImpact, index: &ProjectRepoIndex) -> ImpactMap {
    let count = index.domains.len();
    let around = count as f32 * (NODE_WIDTH + GAP) / std::f32::consts::TAU;
    let radius = around.max(MIN_RADIUS);
    let (rx, ry) = (radius * STRETCH, radius * SQUASH);
    let hub = Spot {
        x: rx + NODE_WIDTH / 2.0 + GAP,
        y: ry + NODE_HEIGHT / 2.0 + GAP,
    };
    let spots = (0..count)
        .map(|at| {
            let turn = at as f32 / count as f32 * std::f32::consts::TAU;
            let angle = turn - std::f32::consts::FRAC_PI_2;
            Spot {
                x: hub.x + rx * angle.cos(),
                y: hub.y + ry * angle.sin(),
            }
        })
        .collect();
    let position = |id: &str| index.domains.iter().position(|domain| domain.id == id);
    let edges = index
        .edges
        .iter()
        .filter_map(|edge| Some((position(&edge.from)?, position(&edge.to)?)))
        .filter(|(from, to)| from != to)
        .collect();
    ImpactMap {
        task_id,
        impact,
        spots,
        hub,
        edges,
        width: hub.x * 2.0,
        height: hub.y * 2.0,
    }
}
