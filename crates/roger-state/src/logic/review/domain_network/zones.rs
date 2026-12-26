use super::activity::LiveTransition;
use super::model::{DomainView, RepoBridge, RepoFrame};
use super::synapse::is_warm;
use roger_core::{Point, Rect};
use roger_protocol::{RepoAppNode, RepoDomainEdge};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneApp {
    pub id: String,
    pub kind: String,
    pub runtime: Option<String>,
    pub primary: bool,
}

/// Titled area of the canvas that holds one repo, or one app of a monorepo.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// Matches the zone key of the nodes inside.
    pub key: String,
    pub repo_id: String,
    pub name: String,
    /// Set when the zone is an app rather than a whole repo.
    pub app: Option<ZoneApp>,
    pub architecture_summary: String,
    pub active_task_count: usize,
    pub overlap_count: usize,
    pub total_reads: usize,
    pub total_edits: usize,
    pub total_domains: usize,
    pub focused_domains: usize,
    pub rect: Rect,
}

impl Zone {
    pub fn is_active(&self) -> bool {
        self.active_task_count > 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PositionedBridge<C> {
    pub bridge: RepoBridge,
    pub curve: C,
    pub active: bool,
}

pub(super) struct ZoneContent {
    pub zone: Zone,
    pub domains: Vec<Arc<DomainView>>,
    pub edges: Vec<RepoDomainEdge>,
    pub transitions: Vec<LiveTransition>,
}

pub(super) struct ZoneGrid {
    gap_x: f32,
    gap_y: f32,
    outer_x: f32,
    outer_y: f32,
    per_row: usize,
    zone_pad: f32,
    min_row_height: f32,
}

pub(super) struct PlacedGrid {
    /// Top-left corner of each zone's content.
    pub origins: Vec<Point>,
    pub width: f32,
    pub height: f32,
}

impl ZoneGrid {
    pub fn place(&self, sizes: &[(f32, f32)]) -> PlacedGrid {
        let mut origins = Vec::with_capacity(sizes.len());
        let mut y = self.outer_y;
        let mut right = 0f32;
        for row in sizes.chunks(self.per_row) {
            let row_height = row
                .iter()
                .map(|size| size.1)
                .fold(self.min_row_height, f32::max);
            let mut x = self.outer_x;
            for (width, height) in row {
                let inset = ((row_height - height) / 2.0 + 0.5).floor();
                origins.push(Point::new(x, y + inset));
                right = right.max(x + width + self.zone_pad);
                x += width + self.gap_x;
            }
            y += row_height + self.gap_y;
        }
        PlacedGrid {
            origins,
            width: (right + self.outer_x).max(640.0),
            height: (y - self.gap_y + self.outer_y + self.zone_pad).max(360.0),
        }
    }

    pub fn zone_rect(&self, origin: Point, (width, height): (f32, f32)) -> Rect {
        let pad = self.zone_pad;
        Rect::new(
            origin.x - pad,
            origin.y - pad,
            width + pad * 2.0,
            height + pad * 2.0,
        )
    }
}

fn app_zone(
    frame: &RepoFrame,
    app: &RepoAppNode,
    domains: Vec<Arc<DomainView>>,
    visible: &HashSet<&str>,
) -> ZoneContent {
    let ids: HashSet<&str> = domains.iter().map(|view| view.node.id.as_str()).collect();
    let both = |from: &str, to: &str| ids.contains(from) && ids.contains(to);
    let stationed: HashSet<&str> = domains
        .iter()
        .flat_map(|view| view.activity.stationed_task_ids.iter().map(String::as_str))
        .collect();
    let zone = Zone {
        key: format!("{}::{}", frame.index.project_id, app.id),
        repo_id: frame.index.project_id.clone(),
        name: app.label.clone(),
        app: Some(ZoneApp {
            id: app.id.clone(),
            kind: app.kind.clone(),
            runtime: app.runtime.clone(),
            primary: app.primary,
        }),
        architecture_summary: app.summary.clone(),
        active_task_count: stationed.len(),
        overlap_count: domains.iter().filter(|v| v.activity.overlap_risk).count(),
        total_reads: domains.iter().map(|v| v.activity.reads).sum(),
        total_edits: domains.iter().map(|v| v.activity.edits).sum(),
        total_domains: domains.len(),
        focused_domains: ids.intersection(visible).count(),
        rect: Rect::default(),
    };
    ZoneContent {
        edges: frame
            .all_edges
            .iter()
            .filter(|edge| both(&edge.from, &edge.to))
            .cloned()
            .collect(),
        transitions: frame
            .live_transitions
            .iter()
            .filter(|flow| both(&flow.from, &flow.to))
            .cloned()
            .collect(),
        zone,
        domains,
    }
}

fn app_zones(frame: &RepoFrame) -> Vec<ZoneContent> {
    let apps = &frame.index.apps;
    if !frame.index.is_monorepo || apps.len() <= 1 || frame.selected_app_id.is_some() {
        return Vec::new();
    }
    let kind_rank = |app: &RepoAppNode| match app.kind.as_str() {
        "app" => 0,
        "package_group" => 1,
        "infra" => 2,
        _ => 3,
    };
    let mut ordered: Vec<&RepoAppNode> = apps.iter().collect();
    ordered.sort_by_key(|app| {
        (
            !app.primary,
            kind_rank(app),
            std::cmp::Reverse(app.file_count),
        )
    });
    let visible: HashSet<&str> = frame
        .visible_domains
        .iter()
        .map(|view| view.node.id.as_str())
        .collect();
    ordered
        .into_iter()
        .filter_map(|app| {
            let domains: Vec<_> = frame
                .all_domains
                .iter()
                .filter(|view| view.app_id().unwrap_or(&apps[0].id) == app.id)
                .cloned()
                .collect();
            (!domains.is_empty()).then(|| app_zone(frame, app, domains, &visible))
        })
        .collect()
}

fn repo_zone(frame: &RepoFrame) -> ZoneContent {
    ZoneContent {
        zone: Zone {
            key: format!("{}::repo", frame.index.project_id),
            repo_id: frame.index.project_id.clone(),
            name: frame.index.repo_name.clone(),
            app: None,
            architecture_summary: frame.index.architecture_summary.clone(),
            active_task_count: frame.active_task_ids.len(),
            overlap_count: frame.overlap_count,
            total_reads: frame.total_reads,
            total_edits: frame.total_edits,
            total_domains: frame.all_domains.len(),
            focused_domains: frame.visible_domains.len(),
            rect: Rect::default(),
        },
        domains: frame.all_domains.clone(),
        edges: frame.all_edges.clone(),
        transitions: frame.live_transitions.clone(),
    }
}

/// Splits frames into zones: one per app for a single monorepo, one per repo for several repos.
/// `None` when a single repo fills the canvas without a zone.
pub(super) fn partition(
    frames: &[RepoFrame],
    app_zone_pad: f32,
    min_row_height: f32,
) -> Option<(Vec<ZoneContent>, ZoneGrid)> {
    if let [frame] = frames {
        let zones = app_zones(frame);
        let grid = ZoneGrid {
            gap_x: 96.0,
            gap_y: 84.0,
            outer_x: 56.0,
            outer_y: 72.0,
            per_row: match zones.len() {
                2 | 4 => 2,
                _ => 3,
            },
            zone_pad: app_zone_pad,
            min_row_height,
        };
        return (zones.len() >= 2).then_some((zones, grid));
    }
    let grid = ZoneGrid {
        gap_x: 112.0,
        gap_y: 88.0,
        outer_x: 56.0,
        outer_y: 64.0,
        per_row: match frames.len() {
            4 => 2,
            count => count.max(1),
        },
        zone_pad: 18.0,
        min_row_height,
    };
    Some((frames.iter().map(repo_zone).collect(), grid))
}

pub(super) struct BridgeLink {
    pub bridge: RepoBridge,
    pub from: usize,
    pub to: usize,
    pub active: bool,
}

/// Bridges to draw between zones, with the indices of the domains they join. Apps join at their
/// largest domain.
pub(super) fn bridge_links(
    frames: &[RepoFrame],
    bridges: &[RepoBridge],
    views: &[&Arc<DomainView>],
) -> Vec<BridgeLink> {
    let link = |bridge: RepoBridge, from: usize, to: usize| BridgeLink {
        bridge,
        from,
        to,
        active: is_warm(views[from]) || is_warm(views[to]),
    };
    let [frame] = frames else {
        let find = |repo_id: &str, domain_id: &str| {
            views
                .iter()
                .position(|view| view.repo_id == repo_id && view.node.id == domain_id)
        };
        return bridges
            .iter()
            .filter_map(|bridge| {
                let from = find(&bridge.from_repo_id, &bridge.from_domain_id)?;
                let to = find(&bridge.to_repo_id, &bridge.to_domain_id)?;
                Some(link(bridge.clone(), from, to))
            })
            .collect();
    };

    let default_app = frame.index.apps.first().map(|app| app.id.as_str());
    let anchor = |app_id: &str| {
        let mut best: Option<usize> = None;
        for (at, view) in views.iter().enumerate() {
            let in_app = view.app_id().or(default_app) == Some(app_id);
            let larger = |best: usize| view.node.file_count > views[best].node.file_count;
            if in_app && best.is_none_or(larger) {
                best = Some(at);
            }
        }
        best
    };
    let label = |view: &DomainView| {
        view.app_label
            .clone()
            .unwrap_or_else(|| view.node.label.clone())
    };
    let repo_id = &frame.index.project_id;
    frame
        .index
        .app_edges
        .iter()
        .filter_map(|edge| {
            let (from, to) = (anchor(&edge.from)?, anchor(&edge.to)?);
            let bridge = RepoBridge {
                id: format!("app-bridge:{}->{}", edge.from, edge.to),
                from_repo_id: repo_id.clone(),
                from_domain_id: views[from].node.id.clone(),
                from_label: label(views[from]),
                to_repo_id: repo_id.clone(),
                to_domain_id: views[to].node.id.clone(),
                to_label: label(views[to]),
                reason: match edge.label.as_str() {
                    "" => "depends on".to_string(),
                    label => label.to_string(),
                },
            };
            Some(link(bridge, from, to))
        })
        .collect()
}
