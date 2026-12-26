use super::activity::{LiveTransition, SynapseKind};
use super::model::DomainView;
use crate::logic::review::text::push_unique;
use roger_protocol::RepoDomainEdge;
use std::collections::HashMap;
use std::sync::Arc;

const WARM_HEAT: f64 = 0.15;
const MAX_TRANSIENT_EDGES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SynapseState {
    Idle,
    Warm,
    Firing,
}

/// A link between two domains, oriented the way agents move when a thread is crossing it.
#[derive(Debug, Clone, PartialEq)]
pub struct DomainEdge<C> {
    pub id: String,
    pub from: String,
    pub to: String,
    pub repo_id: String,
    pub label: String,
    pub kind: String,
    pub curve: C,
    pub state: SynapseState,
    pub activity: Option<SynapseKind>,
    pub overlap_risk: bool,
    pub task_ids: Vec<String>,
    /// Drawn only while a thread moves between domains that have no static edge.
    pub transient: bool,
}

struct EdgeActivity {
    state: SynapseState,
    kind: Option<SynapseKind>,
    task_ids: Vec<String>,
}

pub(super) fn is_warm(view: &DomainView) -> bool {
    !view.activity.stationed_task_ids.is_empty() || view.activity.heat > WARM_HEAT
}

fn kind_if(edited: bool) -> SynapseKind {
    if edited {
        SynapseKind::Edit
    } else {
        SynapseKind::Read
    }
}

fn edge_activity(a: &DomainView, b: &DomainView) -> EdgeActivity {
    let (from, to) = (&a.activity, &b.activity);
    let shared: Vec<String> = from
        .touched_by_task_ids
        .iter()
        .filter(|id| to.touched_by_task_ids.contains(id))
        .cloned()
        .collect();
    if !shared.is_empty() {
        let edited = shared
            .iter()
            .any(|id| from.editing_task_ids.contains(id) || to.editing_task_ids.contains(id));
        return EdgeActivity {
            state: SynapseState::Firing,
            kind: Some(kind_if(edited)),
            task_ids: shared,
        };
    }
    if !is_warm(a) && !is_warm(b) {
        return EdgeActivity {
            state: SynapseState::Idle,
            kind: None,
            task_ids: Vec::new(),
        };
    }
    let mut task_ids = Vec::new();
    for id in [
        &from.stationed_task_ids,
        &to.stationed_task_ids,
        &from.touched_by_task_ids,
        &to.touched_by_task_ids,
    ]
    .into_iter()
    .flatten()
    {
        push_unique(&mut task_ids, id);
    }
    EdgeActivity {
        state: SynapseState::Warm,
        kind: Some(kind_if(from.edits > 0 || to.edits > 0)),
        task_ids,
    }
}

/// Builds static edges plus transient ones for live flows without a static edge. `curve` gets
/// indices into `views`.
pub(super) fn connect<C>(
    id_prefix: &str,
    views: &[Arc<DomainView>],
    edges: &[RepoDomainEdge],
    transitions: &[LiveTransition],
    mut curve: impl FnMut(usize, usize) -> C,
) -> Vec<DomainEdge<C>> {
    let repo_id = views.first().map_or("", |view| view.repo_id.as_str());
    let index: HashMap<&str, usize> = views
        .iter()
        .enumerate()
        .map(|(at, view)| (view.node.id.as_str(), at))
        .collect();
    let ends = |from: &str, to: &str| Some((*index.get(from)?, *index.get(to)?));
    let mut covered = vec![false; transitions.len()];
    let mut out = Vec::new();

    for (i, edge) in edges.iter().enumerate() {
        let Some((from, to)) = ends(&edge.from, &edge.to) else {
            continue;
        };
        let flow = transitions
            .iter()
            .position(|flow| flow.connects(&edge.from, &edge.to));
        let (activity, (from, to)) = match flow {
            Some(at) => {
                let flow = &transitions[at];
                covered[at] = true;
                let activity = EdgeActivity {
                    state: SynapseState::Firing,
                    kind: Some(flow.kind),
                    task_ids: flow.task_ids.clone(),
                };
                let along_flow = if flow.from == edge.from {
                    (from, to)
                } else {
                    (to, from)
                };
                (activity, along_flow)
            }
            None => (edge_activity(&views[from], &views[to]), (from, to)),
        };
        out.push(DomainEdge {
            id: format!("{repo_id}:{id_prefix}{}->{}-{i}", edge.from, edge.to),
            from: views[from].node.id.clone(),
            to: views[to].node.id.clone(),
            repo_id: repo_id.to_string(),
            label: edge.label.clone(),
            kind: edge.kind.clone(),
            curve: curve(from, to),
            overlap_risk: activity.state != SynapseState::Idle
                && (views[from].activity.overlap_risk || views[to].activity.overlap_risk),
            state: activity.state,
            activity: activity.kind,
            task_ids: activity.task_ids,
            transient: false,
        });
    }

    let uncovered = transitions
        .iter()
        .zip(covered)
        .filter(|(_, covered)| !covered)
        .filter_map(|(flow, _)| Some((flow, ends(&flow.from, &flow.to)?)))
        .take(MAX_TRANSIENT_EDGES);
    for (flow, (from, to)) in uncovered {
        out.push(DomainEdge {
            id: format!("{repo_id}:{id_prefix}live:{}->{}", flow.from, flow.to),
            from: flow.from.clone(),
            to: flow.to.clone(),
            repo_id: repo_id.to_string(),
            label: match flow.kind {
                SynapseKind::Edit => "live edit flow",
                SynapseKind::Read => "live read flow",
            }
            .to_string(),
            kind: "live_flow".to_string(),
            curve: curve(from, to),
            state: SynapseState::Firing,
            activity: Some(flow.kind),
            overlap_risk: views[from].activity.overlap_risk || views[to].activity.overlap_risk,
            task_ids: flow.task_ids.clone(),
            transient: true,
        });
    }
    out
}
